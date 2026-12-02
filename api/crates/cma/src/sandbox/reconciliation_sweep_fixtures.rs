use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::{
    profiles::{AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot},
    sandbox::{store::*, *},
    SandboxProfileId, SubjectId,
};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
pub(super) enum Failure {
    Deadline,
    Unavailable,
    Corrupt,
    Delay(Duration),
}

pub(super) struct Store {
    pub(super) inner: InMemorySandboxStore,
    pub(super) calls: Mutex<Vec<(String, String)>>,
    pub(super) pauses: Mutex<Vec<SandboxInactivityPauseRequest>>,
    pub(super) failure: Mutex<Option<(&'static str, String, Failure)>>,
    pub(super) loss_race: Mutex<Option<Sandbox>>,
    pub(super) rotation_race: Mutex<Option<Sandbox>>,
    pub(super) restored_recovery_row: Mutex<Option<Sandbox>>,
    pub(super) delay: Duration,
    /// When set, pause requests are decided by this store instead of being
    /// refused: the fixture candidates have no live runtimes of their own.
    pub(super) pause_decisions: std::sync::OnceLock<InMemorySandboxStore>,
}

impl Store {
    pub(super) fn new(delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            inner: InMemorySandboxStore::default(),
            calls: Mutex::default(),
            pauses: Mutex::default(),
            failure: Mutex::default(),
            loss_race: Mutex::default(),
            rotation_race: Mutex::default(),
            restored_recovery_row: Mutex::default(),
            delay,
            pause_decisions: std::sync::OnceLock::new(),
        })
    }
    pub(super) fn fail(&self, phase: &'static str, key: &str, failure: Failure) {
        *self.failure.lock().unwrap() = Some((phase, key.into(), failure));
    }
    pub(super) fn keys(&self, phase: &str) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == phase)
            .map(|(_, key)| key.clone())
            .collect()
    }
    async fn observe(&self, phase: &str, key: &str) -> Result<(), SandboxStoreError> {
        self.calls.lock().unwrap().push((phase.into(), key.into()));
        let failure = {
            let mut failure = self.failure.lock().unwrap();
            if failure
                .as_ref()
                .is_some_and(|(p, k, _)| *p == phase && k == key)
            {
                failure.take()
            } else {
                None
            }
        };
        match failure.map(|(_, _, f)| f) {
            Some(Failure::Deadline) => std::future::pending().await,
            Some(Failure::Unavailable) => Err(SandboxStoreError::Unavailable("fixture".into())),
            Some(Failure::Corrupt) => Err(SandboxStoreError::Corrupt("fixture".into())),
            Some(Failure::Delay(delay)) => {
                tokio::time::sleep(delay).await;
                Ok(())
            }
            None => {
                if !self.delay.is_zero() {
                    tokio::time::sleep(self.delay).await;
                }
                Ok(())
            }
        }
    }
}

#[async_trait::async_trait]
impl SandboxStore for Store {
    async fn create_sandbox(&self, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        self.inner.create_sandbox(sandbox).await
    }
    async fn get_sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.observe("get", id.as_str()).await?;
        if let Some(row) = self
            .restored_recovery_row
            .lock()
            .unwrap()
            .as_ref()
            .filter(|row| &row.id == id)
        {
            return Ok(Some(row.clone()));
        }
        self.inner.get_sandbox(id).await
    }
    async fn save_sandbox(&self, revision: u64, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        self.inner.save_sandbox(revision, sandbox).await
    }
    async fn unpublished_runtime_recovery_snapshot(
        &self,
        id: &SandboxId,
    ) -> Result<SandboxUnpublishedRecoverySnapshot, SandboxStoreError> {
        self.observe("recovery_snapshot", id.as_str()).await?;
        if let Some(row) = self
            .restored_recovery_row
            .lock()
            .unwrap()
            .as_ref()
            .filter(|row| &row.id == id)
        {
            return Ok(restored_snapshot(row));
        }
        self.inner.unpublished_runtime_recovery_snapshot(id).await
    }
    async fn admit_unpublished_runtime_recovery(
        &self,
        request: SandboxUnpublishedRecoveryRequest,
    ) -> Result<Sandbox, SandboxStoreError> {
        self.observe("recovery_admit", request.snapshot.sandbox.id.as_str())
            .await?;
        {
            let mut restored = self.restored_recovery_row.lock().unwrap();
            if let Some(row) = restored
                .as_mut()
                .filter(|row| row.id == request.snapshot.sandbox.id)
            {
                let admitted_at_ms = layer2_core::seconds_from_rfc3339(&request.requested_at)
                    .and_then(|seconds| i64::try_from(seconds).ok())
                    .and_then(|seconds| seconds.checked_mul(1_000))
                    .ok_or(SandboxStoreError::InvalidTransaction(
                        "invalid operation time",
                    ))?;
                let lease = ActiveOpLease::successor(
                    row.operation_lease(),
                    format!("{}:revision:{}", row.id, row.revision),
                    MajorOpKind::UpdateSandboxImage,
                    "in-memory".into(),
                    admitted_at_ms,
                )
                .ok_or(SandboxStoreError::Conflict)?;
                *row =
                    apply_unpublished_runtime_recovery(&restored_snapshot(row), &request, lease)?
                        .sandbox;
                return Ok(row.clone());
            }
        }
        self.inner.admit_unpublished_runtime_recovery(request).await
    }
    async fn list_sandboxes(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.inner.list_sandboxes(owner, page).await
    }
}

fn restored_snapshot(row: &Sandbox) -> SandboxUnpublishedRecoverySnapshot {
    SandboxUnpublishedRecoverySnapshot {
        sandbox: row.clone(),
        agents: vec![],
        workspaces: vec![],
    }
}

#[async_trait::async_trait]
impl SandboxReconciliationStore for Store {
    async fn sandbox_runtime_authority(
        &self,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.observe("authority", page.cursor.as_deref().unwrap_or("start"))
            .await?;
        if let Some(row) = self.restored_recovery_row.lock().unwrap().as_ref() {
            return Ok(Page {
                items: vec![row.clone()],
                next: None,
            });
        }
        self.inner
            .sandbox_runtime_authority(&PageRequest {
                limit: 2,
                cursor: page.cursor.clone(),
            })
            .await
    }
    async fn recover_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        let id = request.sandbox_id.clone();
        self.observe("loss", id.as_str()).await?;
        let race = self.loss_race.lock().unwrap().take();
        if let Some(newer) = race {
            self.inner.save_sandbox(newer.revision - 1, newer).await?;
        }
        let outcome = self.inner.recover_runtime_loss(request).await?;
        self.observe("loss_reply", id.as_str()).await?;
        Ok(outcome)
    }
    async fn unowned_runtime_authority(
        &self,
        id: &SandboxId,
        _generation: u64,
        _runtime: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.observe("runtime_fence", id.as_str()).await?;
        Ok(false)
    }
}

#[async_trait::async_trait]
impl SandboxMaintenanceStore for Store {
    async fn sandbox_maintenance_candidates(
        &self,
        page: &PageRequest,
    ) -> Result<Page<SandboxId>, SandboxStoreError> {
        self.observe("candidates", page.cursor.as_deref().unwrap_or("start"))
            .await?;
        // Fixture rows stand for live Sandboxes. Like production, a terminal
        // Retired row is never a maintenance candidate.
        let mut request = PageRequest {
            limit: 2,
            cursor: page.cursor.clone(),
        };
        let mut items = Vec::new();
        let exhausted = loop {
            let authority = self.inner.sandbox_runtime_authority(&request).await?;
            items.extend(
                authority
                    .items
                    .into_iter()
                    .filter(|sandbox| sandbox.status != SandboxStatus::Retired)
                    .map(|sandbox| sandbox.id),
            );
            if items.len() > 2 {
                break false;
            }
            match authority.next {
                Some(next) => request.cursor = Some(next),
                None => break true,
            }
        };
        items.truncate(2);
        let next = (!exhausted).then(|| items[1].to_string());
        Ok(Page { items, next })
    }
    async fn schedule_inactivity_pause(
        &self,
        request: SandboxInactivityPauseRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        self.observe("pause", request.sandbox_id.as_str()).await?;
        self.pauses.lock().unwrap().push(request.clone());
        match self.pause_decisions.get() {
            Some(decisions) => decisions.schedule_inactivity_pause(request).await,
            None => Ok(SandboxMaintenanceOutcome::NotEligible),
        }
    }
    async fn schedule_image_rotation(
        &self,
        request: SandboxImageRotationRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        let race = self.rotation_race.lock().unwrap().take();
        if let Some(incumbent) = race {
            assert_eq!(incumbent.id, request.sandbox_id);
            self.inner
                .save_sandbox(incumbent.revision - 1, incumbent)
                .await?;
        }
        let id = request.sandbox_id.clone();
        let outcome = self.inner.schedule_image_rotation(request).await?;
        if outcome == SandboxMaintenanceOutcome::Scheduled {
            self.observe("rotation_scheduled", id.as_str()).await?;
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

pub(in crate::sandbox::reconciliation::sweep) fn sandbox(index: usize) -> Sandbox {
    let now = "2026-09-05T00:00:00Z".to_string();
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    let now_ms = i64::try_from(layer2_core::seconds_from_rfc3339(&now).unwrap()).unwrap() * 1000;
    let mut sandbox = Sandbox {
        id: SandboxId(format!("sbx_{index:03}")),
        owner: SubjectId::new("owner"),
        name: format!("fixture-{index}"),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            always_on: None,
            id: SandboxProfileId("sbp_fixture".into()),
            revision: 1,
            digest: "a".repeat(64),
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1000,
                memory_mib: 1024,
                service_scopes: vec![],
                agent_provider: AgentProvider::default(),
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 1,
                max_agents_per_workspace: 1,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            },
        },
        status: SandboxStatus::Provisioning,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            reaches: vec![],
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(now.clone()),
        limits: SandboxLimits {
            max_workspaces: 1,
            max_agents_per_workspace: 1,
        },
        lifecycle: Default::default(),
        last_activity_at: now.clone(),
        created_at: now.clone(),
        updated_at: now,
        retired_at: None,
        purge_after: None,
        revision: 1,
    };
    sandbox.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        format!("create:{}", sandbox.id),
        MajorOpKind::ProvisionSandbox,
        "fixture-worker".into(),
        now_ms,
    ));
    sandbox
}

pub(super) async fn setup(count: usize, delay: Duration) -> (Arc<Store>, SandboxReconciler) {
    let store = Store::new(delay);
    for index in 0..count {
        let sandbox = sandbox(index);
        sandbox.validate().unwrap();
        store.create_sandbox(sandbox).await.unwrap();
    }
    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let policy = SandboxPolicy {
        max_sandboxes_per_owner: 10,
        max_sandboxes_per_visitor: 1,
        inactivity_pause_after_seconds: 900,
        checkpoint_interval_seconds: layer2_core::DEFAULT_CHECKPOINT_INTERVAL_SECONDS,
        retention_grace: Duration::from_secs(60),
        baseline_services: vec![],
    };
    let reconciler = SandboxReconciler::new(
        store.clone(),
        Arc::new(adapter),
        Arc::new(policy),
        "test".into(),
    );
    (store, reconciler)
}

#[derive(Clone, Default)]
pub(super) struct Output(pub(super) Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Output {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

pub(in crate::sandbox::reconciliation::sweep) mod mongo {
    use super::*;
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox_shard_id;
    use layer3_adapter::{RuntimeHandle, SandboxSpec};
    use mongodb::bson::{doc, Document};
    use mongodb::event::{command::CommandEvent, EventHandler};
    use mongodb::options::ClientOptions;
    use mongodb::{Client, Database};

    pub(in crate::sandbox::reconciliation::sweep) async fn traced_mongo(
    ) -> (Database, MongoSandboxStore, Arc<Mutex<Vec<Document>>>) {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("CHRONO_TEST_MONGODB_URI must point at a disposable replica set");
        let mut options = ClientOptions::parse(uri).await.unwrap();
        let queries = Arc::new(Mutex::new(Vec::new()));
        let trace = queries.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                if event.command.get_str("find").ok() == Some("sandboxes") {
                    trace.lock().unwrap().push(event.command);
                }
            }
        }));
        let client = Client::with_options(options).unwrap();
        let name = format!("cma_b6_{}", uuid::Uuid::new_v4().simple());
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        (client.database(&name), store, queries)
    }

    pub(in crate::sandbox::reconciliation::sweep) async fn insert(
        db: &Database,
        store: &MongoSandboxStore,
        index: usize,
    ) -> SandboxId {
        let row = sandbox(index);
        let id = row.id.clone();
        store.create_sandbox(row).await.unwrap();
        let shard = i32::from(sandbox_shard_id(id.as_str()));
        let result = db
            .collection::<Document>("sandboxes")
            .update_one(
                doc! {"_id": id.as_str()},
                doc! {"$set": {"shard_id": shard}},
            )
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
        id
    }

    pub(in crate::sandbox::reconciliation::sweep) async fn reconciler(
        store: Arc<MongoSandboxStore>,
        routing: DispatchRouting,
        registered: bool,
    ) -> (SandboxReconciler, RuntimeHandle) {
        let (_, fixture) = setup(0, Duration::ZERO).await;
        let orphan = fixture
            .adapter
            .provision(&SandboxSpec {
                sandbox_id: "sbx_orphan".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        let reconciler = SandboxReconciler::new(
            store.clone(),
            fixture.adapter,
            fixture.policy,
            "test".into(),
        )
        .with_dispatch_routing(routing, store, registered);
        (reconciler, orphan)
    }

    pub(in crate::sandbox::reconciliation::sweep) async fn contains_runtime(
        reconciler: &SandboxReconciler,
        handle: &RuntimeHandle,
    ) -> bool {
        reconciler
            .adapter
            .runtime_inventory()
            .await
            .unwrap()
            .iter()
            .any(|row| &row.handle == handle)
    }

    pub(in crate::sandbox::reconciliation::sweep) async fn finish(reconciler: &SandboxReconciler) {
        for _ in 0..8 {
            if reconciler.run_due(SystemTime::now()).await.unwrap() {
                return;
            }
        }
        panic!("healthy reconciliation failed to finish");
    }
}
