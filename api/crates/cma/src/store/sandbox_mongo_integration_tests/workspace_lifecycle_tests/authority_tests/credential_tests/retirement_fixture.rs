use super::*;
use crate::sandbox::worker::{
    LiveAgentStopper, ProfileWorkspaceProvisioner, SandboxDependencyError, SandboxWorker,
    SandboxWorkerConfig, SandboxWorkerDependencies,
};
use crate::sandbox::LiveAgentRegistry;
use layer2_core::profiles::store::InMemoryProfileStore;
use layer2_core::sandbox::{
    AgentOperationService, DurableAgentUpdateRecorder, FixedSandboxCredentialPrerequisite,
    SandboxPolicy, SandboxService,
};
use layer3_adapter::{
    codex::{CodexAdapter, CodexSandboxSpec},
    RuntimeHandle,
};

struct EmptyChildren;
#[async_trait::async_trait]
impl LiveAgentStopper for EmptyChildren {
    async fn stop_live_agents(
        &self,
        _: &Sandbox,
        _: Option<&RuntimeHandle>,
        _: &str,
    ) -> Result<(), SandboxDependencyError> {
        Ok(())
    }
}
#[async_trait::async_trait]
impl ProfileWorkspaceProvisioner for EmptyChildren {
    async fn create_profile_workspace(
        &self,
        _: &Sandbox,
        _: &RuntimeHandle,
        _: &WorkspaceProfileRef,
        _: u16,
        _: &str,
    ) -> Result<(), SandboxDependencyError> {
        panic!("retirement must not prepare a workspace")
    }
}

pub(super) struct ScanObserver {
    inner: Arc<ManagedSandboxCredentials>,
    pub scans: std::sync::atomic::AtomicUsize,
}
#[async_trait::async_trait]
impl SandboxCredentialController for ScanObserver {
    async fn issue(
        &self,
        _: &Sandbox,
        _: u64,
        _: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        panic!("retirement must not mint")
    }
    async fn material(
        &self,
        id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialError> {
        self.inner.material(id, generation).await
    }
    async fn custodied(&self, id: &SandboxId) -> Result<Vec<CredentialMaterial>, CredentialError> {
        let rows = self.inner.custodied(id).await?;
        assert!(rows.is_empty());
        self.scans.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(rows)
    }
    async fn forget(&self, id: &SandboxId, generation: u64) -> Result<(), CredentialError> {
        self.inner.forget(id, generation).await
    }
    async fn revoke(&self, sandbox: &Sandbox, id: &str) -> Result<(), CredentialError> {
        self.inner.revoke(sandbox, id).await
    }
    async fn settle_revocations(&self, sandbox: &Sandbox) -> Result<(), CredentialError> {
        self.inner.settle_revocations(sandbox).await
    }
}

pub(super) async fn begin(f: &Fixture) -> (Arc<SandboxWorker>, Arc<ScanObserver>) {
    begin_with_store(f, Arc::new(peer(&f.name).await)).await
}

pub(super) async fn begin_with_store(
    f: &Fixture,
    store: Arc<MongoSandboxStore>,
) -> (Arc<SandboxWorker>, Arc<ScanObserver>) {
    begin_with_policy(
        f,
        store,
        SandboxPolicy {
            retention_grace: Duration::ZERO,
            ..SandboxPolicy::default()
        },
    )
    .await
}

pub(super) async fn begin_with_policy(
    f: &Fixture,
    store: Arc<MongoSandboxStore>,
    policy: SandboxPolicy,
) -> (Arc<SandboxWorker>, Arc<ScanObserver>) {
    let registry = Arc::new(LiveAgentRegistry::default());
    let spec = CodexSandboxSpec::default();
    let image = spec.deployment.image.uri.clone();
    let (adapter, _) = CodexAdapter::in_memory(spec);
    let credentials = Arc::new(ScanObserver {
        inner: f.controller.clone(),
        scans: Default::default(),
    });
    let worker = SandboxWorker::new(
        SandboxWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(adapter),
            credentials: credentials.clone(),
            workspaces: Arc::new(EmptyChildren),
            agents: Arc::new(EmptyChildren),
            registry: registry.clone(),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry),
        },
        SandboxWorkerConfig::new("retirement", "work-contract", image, policy.clone()),
    );
    let service = SandboxService::new(
        store.clone(),
        Arc::new(InMemoryProfileStore::default()),
        policy,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    let owner = Caller::new(
        f.claim.owner.clone(),
        Authorization::new([Capability::DeleteOwnSandbox]),
    );
    let retiring = service.delete(&owner, &f.claim.id).await.unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    (worker, credentials)
}

pub(super) async fn retire(f: &Fixture) -> (Arc<SandboxWorker>, Arc<ScanObserver>) {
    let (worker, credentials) = begin(f).await;
    for _ in 0..12 {
        let row = f.store.get_sandbox(&f.claim.id).await.unwrap().unwrap();
        if row.status == SandboxStatus::Retired {
            assert_eq!(row.work.step, SandboxWorkStep::WaitForPurge);
            return (worker, credentials);
        }
        assert!(worker
            .run_one(&f.claim.id, SystemTime::now())
            .await
            .unwrap());
    }
    panic!("retirement did not settle")
}

pub(super) async fn settlement_store(f: &Fixture, app_name: &str) -> MongoSandboxStore {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app_name.into());
    options.retry_writes = Some(false);
    let client = Client::with_options(options).unwrap();
    MongoSandboxStore::open(&client, &f.name).await.unwrap()
}

pub(super) async fn lose_settlement_acknowledgement(f: &Fixture, app_name: &str) {
    f.client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
            "data": {"failCommands": ["update"], "appName": app_name,
                "writeConcernError": {"code": 64_i32, "errmsg": "fixture lost settlement ack"}},
        })
        .await
        .unwrap();
}
