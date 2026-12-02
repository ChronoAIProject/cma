use super::super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{
    DurableSandboxReceiverCustody, MongoOperationGrant, SandboxEpochReceiver,
};
use crate::sandbox::credential::tests::RoutedCredentialProvider;
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::sandbox::funding::NoopFundingAdapter;
use crate::sandbox::native_image_update::NativeImageUpdate;
use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture as MongoFixture, LeaseTiming};
use crate::store::{
    DefaultProfileSpec, MongoProfileStore, MongoSandboxCredentialStore, MongoSandboxStore,
};
use layer2_core::profiles::ThinkingEffort;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use layer2_core::sandbox::SandboxCredentialSource;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner, SANDBOX_RECEIVER_LEASE_MS,
};
use mongodb::bson::doc;

/// Real numbered Sandbox operations with the deterministic native provider.
pub(in crate::sandbox::worker_tests) struct FencedNativeFixture {
    pub(in super::super) provider: Fixture,
    pub(in super::super) mongo: MongoFixture,
    pub(in crate::sandbox::worker_tests) store: Arc<MongoSandboxStore>,
    custody: Arc<MongoSandboxCredentialStore>,
    managed: Option<RoutedCredentialProvider>,
}

impl FencedNativeFixture {
    pub(in crate::sandbox::worker_tests) async fn new() -> Self {
        Self::new_with_commands(Vec::new()).await
    }

    pub(in crate::sandbox::worker_tests) async fn new_with_commands(commands: Vec<String>) -> Self {
        let mongo = MongoFixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
        mongo
            .rows
            .delete_one(doc! {"_id": mongo.ctx.resource_id()})
            .await
            .unwrap();
        let store = Arc::new(mongo.store.clone());
        let profiles = MongoProfileStore::open(&mongo.client, &mongo.rows.namespace().db)
            .await
            .unwrap();
        profiles
            .seed_default_profiles(
                &DefaultProfileSpec {
                    cpu_millis: 1_000,
                    memory_mib: 1_024,
                    agent_model: "fixture-model".into(),
                    agent_effort: ThinkingEffort::High,
                },
                ProfileCapacityBounds {
                    min_cpu_millis: 100,
                    max_cpu_millis: 8_000,
                    min_memory_mib: 128,
                    max_memory_mib: 16_384,
                },
                &[],
            )
            .await
            .unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let harness = Harness::new(commands, 0, Duration::from_secs(60)).await;
        let homes = home_tests::Homes::new(&harness);
        let mut backend = NativeBackend::new(harness.backend.clone());
        backend
            .retirement_records
            .store
            .set(harness.store.clone())
            .ok()
            .unwrap();
        backend.pools = Some(super::super::super::native_pool_tests::pools_with_store(
            store.clone(),
            &[],
        ));
        let provider = Fixture {
            harness,
            homes,
            backend,
            reopen_output_refusal: false,
            publisher_reopen_fallback: false,
            park_runtime_update_sandbox: None,
            retry_delay: Duration::from_secs(5),
        };
        Self {
            provider,
            mongo,
            store,
            custody,
            managed: None,
        }
    }

    pub(in crate::sandbox::worker_tests) async fn new_managed(commands: Vec<String>) -> Self {
        let mut fixture = Self::new_with_commands(commands).await;
        fixture.managed = Some(RoutedCredentialProvider::new(fixture.custody.clone()).await);
        fixture
    }

    pub(in crate::sandbox::worker_tests) fn managed_provider(&self) -> &RoutedCredentialProvider {
        self.managed
            .as_ref()
            .expect("fixture uses managed credentials")
    }

    pub(in crate::sandbox::worker_tests) async fn create(&self) -> Sandbox {
        let mut sandbox = self.provider.harness.create().await;
        let material = if self.managed.is_none() {
            let key =
                ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
            sandbox.credential.source = SandboxCredentialSource::Provided {
                key_sha256: key.sha256(),
            };
            Some(
                ManagedSandboxCredentials::provided_material(
                    &sandbox.id,
                    &sandbox.owner,
                    &[],
                    &key,
                )
                .unwrap(),
            )
        } else {
            None
        };
        let id = sandbox.id.clone();
        let name = sandbox.name.clone();
        self.store
            .admit_sandbox(
                SandboxAdmission::new(
                    sandbox,
                    SandboxAdmissionName::Allocate(name),
                    1,
                    layer2_core::now_rfc3339(),
                )
                .unwrap(),
            )
            .await
            .unwrap();
        if let Some(material) = material {
            self.custody.insert(material).await.unwrap();
        }
        self.stored(&id).await
    }

    pub(in crate::sandbox::worker_tests) async fn stored(&self, id: &SandboxId) -> Sandbox {
        self.store.get_sandbox(id).await.unwrap().unwrap()
    }

    pub(in crate::sandbox::worker_tests) fn adapter(&self, image: &str) -> Arc<dyn SandboxAdapter> {
        self.provider.adapter(image)
    }

    pub(in crate::sandbox::worker_tests) fn backend(&self) -> &NativeBackend {
        &self.provider.backend
    }

    pub(in crate::sandbox::worker_tests) fn runtime_observations(&self) -> &InMemoryHostedBackend {
        &self.provider.harness.backend
    }

    pub(in crate::sandbox::worker_tests) fn database(&self) -> mongodb::Database {
        self.mongo.client.database(&self.mongo.rows.namespace().db)
    }

    pub(in crate::sandbox::worker_tests) fn policy(&self) -> SandboxPolicy {
        self.provider.harness.policy.clone()
    }

    pub(in crate::sandbox::worker_tests) fn worker(&self, image: &str) -> Arc<SandboxWorker> {
        self.worker_for(image, "fixture-member")
    }

    pub(in crate::sandbox::worker_tests) fn worker_for(
        &self,
        image: &str,
        holder: &str,
    ) -> Arc<SandboxWorker> {
        let harness = &self.provider.harness;
        let managed = self
            .managed
            .as_ref()
            .map(|provider| provider.controller.clone());
        let credentials: Arc<dyn SandboxCredentialController> = match &managed {
            Some(controller) => controller.clone(),
            None => harness.credentials.clone(),
        };
        let adapter = self.adapter(image);
        let mut config = SandboxWorkerConfig::new(holder, "test", image, harness.policy.clone())
            .with_home_policy(Some(self.provider.home_policy()));
        config.retry_delay = self.provider.retry_delay;
        let worker = SandboxWorker::new(
            harness.worker_dependencies(self.store.clone(), adapter.clone(), credentials.clone()),
            config,
        );
        let receiver = DurableSandboxReceiverCustody::new(
            Arc::new(MongoOperationGrant {
                store: self.store.clone(),
                routing: DispatchRouting::fixture(),
            }),
            Arc::new(Receiver {
                adapter: adapter.clone(),
                challenge: Mutex::new(None),
            }),
        );
        worker
            .install_scoped_operations(
                self.store.clone(),
                receiver,
                RetainedSandboxEffects {
                    worker: Arc::downgrade(&worker),
                    store: self.store.clone(),
                    managed_credentials: managed,
                    credential_store: self.custody.clone(),
                    image_update: NativeImageUpdate::new(
                        self.store.clone(),
                        adapter,
                        Arc::new(NoopFundingAdapter),
                        credentials,
                        self.custody.clone(),
                        "test".into(),
                    ),
                },
            )
            .unwrap();
        worker
    }

    pub(in super::super) async fn context(&self, id: &SandboxId) -> OperationContext {
        self.store
            .read_admitted_sandbox_operation(id, layer2_core::sandbox_shard_id(id.as_str()))
            .await
            .unwrap()
            .unwrap()
    }

    pub(in super::super) async fn retry_at(&self, id: &SandboxId) -> Option<SystemTime> {
        let row = self
            .mongo
            .rows
            .find_one(doc! {"_id": id.as_str()})
            .await
            .unwrap()
            .unwrap();
        row.get_i64("op_retry_at_ms").ok().map(|stamp| {
            SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(stamp).unwrap())
        })
    }

    pub(in super::super) async fn step(&self, id: &SandboxId, now: SystemTime, image: &str) {
        let due = self.retry_at(id).await.map_or(now, |retry| retry.max(now));
        if let Ok(wait) = due.duration_since(SystemTime::now()) {
            tokio::time::sleep(wait).await;
        }
        let progressed = self
            .worker(image)
            .run_one(id, SystemTime::now())
            .await
            .unwrap();
        let stored = self.stored(id).await;
        assert!(
            progressed
                || self
                    .retry_at(id)
                    .await
                    .is_some_and(|retry| retry > SystemTime::now()),
            "numbered operation did not run: {stored:?}"
        );
    }

    pub(in crate::sandbox::worker_tests) async fn drive(
        &self,
        id: &SandboxId,
        status: SandboxStatus,
        image: &str,
    ) -> Sandbox {
        for _ in 0..20 {
            let current = self.stored(id).await;
            if current.status == status {
                if status == SandboxStatus::Active {
                    assert_eq!(
                        self.provider
                            .backend
                            .calls
                            .snapshot()
                            .iter()
                            .filter(|call| call.as_str() == "create")
                            .count(),
                        1
                    );
                }
                return current;
            }
            assert_ne!(
                current.status,
                SandboxStatus::Failed,
                "{:?}",
                current.failure
            );
            self.step(
                id,
                stamp_time(&current.work.ready_at).max(SystemTime::now()),
                image,
            )
            .await;
        }
        panic!(
            "numbered operation did not reach {status:?}: {:?}",
            self.stored(id).await
        );
    }

    pub(in crate::sandbox::worker_tests) async fn pause(&self, active: &Sandbox) -> Sandbox {
        self.store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
                active.id.clone(),
                active.owner.clone(),
                layer2_core::now_rfc3339(),
                None,
            ))
            .await
            .unwrap();
        self.drive(&active.id, SandboxStatus::Paused, &runtime_image())
            .await
    }

    pub(in crate::sandbox::worker_tests) async fn prepare_agent(
        &mut self,
        active: &Sandbox,
        now: SystemTime,
        number: u64,
    ) -> layer2_core::sandbox::Agent {
        use layer2_core::profiles::WorkspaceProfileSnapshot;
        use layer2_core::sandbox::store::WorktreeStore;
        use layer2_core::sandbox::{
            Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
        };
        // Use the existing typed provider setup to obtain its real conversation
        // and Worktree receipts, then persist the represented topology in Mongo.
        let adapter = self.adapter(&active.runtime.as_ref().unwrap().runtime_version);
        crate::sandbox::runtime_attachment::adopt_bound_runtime(adapter.as_ref(), active, "test")
            .await
            .unwrap();
        self.provider.harness.adapter = adapter;
        let mut agent =
            lifecycle_recovery_tests::prepare_agent(&self.provider.harness, active, now, number)
                .await;
        let worktree = self
            .provider
            .harness
            .store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let name = format!("project-{number}");
        let published = self
            .provider
            .backend
            .snapshot()
            .await
            .workspaces
            .get(&name)
            .unwrap()
            .clone();
        assert_eq!(published.workspace_id, agent.workspace_id.as_str());
        assert_eq!(published.resolved_commit, worktree.base_commit);
        let profile = WorkspaceProfileContent {
            name: name.clone(),
            location: WorkspaceLocation::Directory { name: name.clone() },
            setup_commands: Vec::new(),
            agent_profiles: Vec::new(),
        };
        let stamp = rfc3339_at(now);
        let workspace = Workspace {
            id: agent.workspace_id.clone(),
            sandbox_id: active.id.clone(),
            owner: active.owner.clone(),
            origin: WorkspaceOrigin::Manual,
            profile: WorkspaceProfileSnapshot {
                id: WorkspaceProfileId::generate(),
                revision: 1,
                digest: layer2_core::profiles::content_digest(&profile).unwrap(),
                content: profile,
            },
            name,
            path: published.path,
            source: WorkspaceSource::Empty,
            resolved_commit: Some(published.resolved_commit),
            status: WorkspaceStatus::Ready,
            work: WorkspaceWorkState::new(stamp.clone()),
            next_worktree_number: 2,
            created_at: stamp.clone(),
            ready_at: Some(stamp),
            failed: None,
            removed_at: None,
            revision: 1,
        };
        worktree.validate_prerequisites(&workspace).unwrap();
        self.store
            .create_workspace(workspace.clone())
            .await
            .unwrap();
        assert_eq!(
            self.store.get_workspace(&workspace.id).await.unwrap(),
            Some(workspace)
        );
        self.store.create_worktree(worktree.clone()).await.unwrap();
        assert_eq!(
            self.store.get_worktree(&worktree.id).await.unwrap(),
            Some(worktree)
        );
        self.store
            .insert_retained_history_fixture(&mut agent, &rfc3339_at(now))
            .await;
        assert_eq!(
            self.store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        agent
    }

    pub(in crate::sandbox::worker_tests) async fn finish(&self) {
        self.database().drop().await.unwrap();
    }
}

struct Receiver {
    adapter: Arc<dyn SandboxAdapter>,
    challenge: Mutex<Option<(RuntimeHandle, SandboxOwnerChallenge)>>,
}

impl Receiver {
    async fn observe(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
    ) -> Result<(), SandboxStoreError> {
        let status = self
            .adapter
            .runtime_status(handle)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        if status.sandbox_id != owner.runtime.sandbox_id
            || status.generation != owner.runtime.generation
            || status.home_identity != owner.runtime.home_identity
            || status.boot_id != owner.runtime.boot_id
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for Receiver {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        self.observe(handle, owner).await?;
        let challenge = SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: uuid::Uuid::new_v4().to_string(),
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        };
        *self.challenge.lock().unwrap() = Some((handle.clone(), challenge.clone()));
        Ok(challenge)
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        let admitted = self.challenge.lock().unwrap().take();
        let Some((expected_handle, challenge)) = admitted else {
            return Err(SandboxStoreError::Conflict);
        };
        if &expected_handle != handle
            || challenge.owner != confirmation.owner
            || challenge.nonce != confirmation.nonce
        {
            return Err(SandboxStoreError::Conflict);
        }
        self.observe(handle, &confirmation.owner).await?;
        Ok(SandboxOwnerAcknowledgement {
            owner: confirmation.owner.clone(),
        })
    }
}
