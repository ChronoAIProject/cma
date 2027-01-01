use super::{native_provider::NativeProvider, *};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{
    DurableSandboxReceiverCustody, MongoOperationGrant, SandboxEpochReceiver,
};
use crate::outbox::authority::StoredHomeAuthority;
use crate::outbox::home::{tests::settle_claimed_home, HomeRelease};
use crate::sandbox::{
    agent_worker::support::effects::ScopedAgentOperations,
    credential::{tests::RoutedCredentialProvider, SandboxCredentialCustody},
    funding::NoopFundingAdapter,
    native_image_update::NativeImageUpdate,
    scoped_sandbox_effects::{RetainedSandboxEffects, SandboxReceiver},
    workspace_worker::DurableProfileWorkspaceProvisioner,
};
use crate::store::outbox_debts::{ClaimOutcome, DebtPayload, WriteDisposition};
use crate::store::{
    DefaultProfileSpec, MongoBindingCredentials, MongoProfileStore, MongoSandboxCredentialStore,
    MongoSandboxStore,
};
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, PROTOCOL_VERSION};
use layer2_core::profiles::PublicValueTestScanner;
use layer2_core::profiles::ThinkingEffort;
use layer2_core::{sandbox_shard_id, OutboxStatus};
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner, SANDBOX_RECEIVER_LEASE_MS,
};
use layer3_adapter::{HomeVolumeMode, HomeVolumePolicy};
use mongodb::bson::{doc, DateTime, Document};

const MEMBER: &str = "fixture-member";
const DEPLOYMENT: &str = "binding-fixture";
const BOUNDS: ProfileCapacityBounds = ProfileCapacityBounds {
    min_cpu_millis: 250,
    max_cpu_millis: 8000,
    min_memory_mib: 512,
    max_memory_mib: 16384,
};

pub(super) struct Fixture {
    pub(super) database: mongodb::Database,
    pub(super) store: Arc<MongoSandboxStore>,
    profiles: Arc<MongoProfileStore>,
    pub(super) custody: Arc<MongoSandboxCredentialStore>,
    pub(super) provider: RoutedCredentialProvider,
    pub(super) backend: Arc<NativeProvider>,
    pub(super) adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    registry: Arc<LiveAgentRegistry>,
    policy: SandboxPolicy,
    pub(super) worker: Arc<SandboxWorker>,
    pub(super) agent_worker: Arc<AgentWorker>,
}

impl Fixture {
    pub(super) async fn open() -> Self {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let client = database.client();
        let name = database.name();
        let profiles = Arc::new(MongoProfileStore::open(client, name).await.unwrap());
        profiles
            .seed_default_profiles(
                &DefaultProfileSpec {
                    cpu_millis: 1000,
                    memory_mib: 2048,
                    agent_model: "test".into(),
                    agent_effort: ThinkingEffort::Medium,
                },
                BOUNDS,
                &PublicValueTestScanner([]),
            )
            .await
            .unwrap();
        let store = Arc::new(store.enable_agent_ownership(MEMBER.into()).await.unwrap());
        let routing = DispatchRouting::fixture();
        store
            .install_sandbox_admission_routing(routing.clone())
            .unwrap();
        let ownership = OwnershipCoordinator::register(
            store.agent_ownership.as_ref().unwrap().clone(),
            Member {
                instance_id: MEMBER.into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://binding-fixture.invalid".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 8,
            },
        )
        .await
        .unwrap();
        let registry = Arc::new(LiveAgentRegistry::default());
        registry.install_ownership(ownership.clone());
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let provider = RoutedCredentialProvider::new(custody.clone()).await;
        let image = format!("ghcr.io/fixture/runtime@sha256:{}", "a".repeat(64));
        let mut spec = CodexSandboxSpec::default();
        spec.deployment.image.uri.clone_from(&image);
        let backend = Arc::new(NativeProvider::new(
            layer3_adapter::HomeVolumeScope::from_authority(
                "native-pool-admission-v1",
                &["fixture", "fixture", DEPLOYMENT],
            )
            .unwrap(),
        ));
        let adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>> =
            Arc::new(CodexAdapter::new(backend.clone(), spec).with_home_volumes(backend.clone()));
        let policy = SandboxPolicy {
            retention_grace: Duration::from_secs(60),
            ..Default::default()
        };
        let workspace_worker = WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: store.clone(),
                adapter: adapter.clone(),
            },
            WorkspaceWorkerConfig::new(MEMBER, DEPLOYMENT).with_replicas(true),
        );
        let workspaces = WorkspaceService::new(store.clone(), profiles.clone())
            .with_connections(Arc::new(FixedSandboxCredentialPrerequisite::SetupRequired));
        let updates = DurableAgentUpdateRecorder::new(store.clone());
        let operations = AgentOperationService::new(store.clone(), registry.clone());
        let worker = SandboxWorker::new(
            SandboxWorkerDependencies {
                store: store.clone(),
                adapter: adapter.clone(),
                credentials: provider.controller.clone(),
                workspaces: Arc::new(DurableProfileWorkspaceProvisioner::new(
                    workspaces,
                    workspace_worker,
                )),
                registry: registry.clone(),
            },
            SandboxWorkerConfig::new(MEMBER, DEPLOYMENT, image, policy.clone()).with_home_policy(
                Some(HomeVolumePolicy {
                    mode: HomeVolumeMode::NativeVctEmptyV1,
                    storage_class: "fixture-storage".into(),
                    capacity_gib: 64,
                    template_name: String::new(),
                    template_generation: String::new(),
                }),
            ),
        );
        let receiver = DurableSandboxReceiverCustody::new(
            Arc::new(MongoOperationGrant {
                store: store.clone(),
                routing,
            }),
            Arc::new(Receiver {
                adapter: adapter.clone(),
                challenges: Mutex::default(),
            }),
        );
        let receiver = Arc::new(receiver);
        worker
            .install_scoped_operations(
                store.clone(),
                SandboxReceiver(receiver),
                RetainedSandboxEffects {
                    worker: Arc::downgrade(&worker),
                    store: store.clone(),
                    managed_credentials: Some(provider.controller.clone()),
                    credential_store: custody.clone(),
                    image_update: NativeImageUpdate::new(
                        store.clone(),
                        adapter.clone(),
                        Arc::new(NoopFundingAdapter),
                        provider.controller.clone(),
                        custody.clone(),
                        DEPLOYMENT.into(),
                    ),
                },
            )
            .unwrap();
        worker.install_sealed_retirements(store.clone()).unwrap();
        worker
            .install_managed_credential_maintenance(provider.controller.clone(), custody.clone())
            .unwrap();
        let agent_worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: store.clone(),
                adapter: adapter.clone(),
                skills: Arc::new(crate::sandbox::agent_skills::EmptyAgentSkillResolver),
                registry: registry.clone(),
                updates,
                operations,
            },
            AgentWorkerConfig::new(MEMBER, DEPLOYMENT).with_ownership(Some(ownership)),
        );
        agent_worker
            .install_scoped_operations(
                ScopedAgentOperations {
                    controls: agent_worker.mongo_controls(store.clone()),
                    connections: agent_worker.scoped_connections(store.clone()),
                },
                store.scoped_agent_startup_writes().unwrap(),
                layer3_adapter::codex::CodexConfig::default(),
            )
            .unwrap();
        Self {
            database,
            store,
            profiles,
            custody,
            provider,
            backend,
            adapter,
            registry,
            policy,
            worker,
            agent_worker,
        }
    }

    pub(super) fn service(&self) -> Arc<BindingService> {
        let prerequisite = Arc::new(FixedSandboxCredentialPrerequisite::SetupRequired);
        BindingService::new(
            self.store.clone(),
            BindingResources {
                sandboxes: SandboxService::new(
                    self.store.clone(),
                    self.profiles.clone(),
                    self.policy.clone(),
                    prerequisite.clone(),
                ),
                workspaces: WorkspaceService::new(self.store.clone(), self.profiles.clone())
                    .with_connections(prerequisite.clone()),
                agents: AgentService::new(
                    self.store.clone(),
                    self.profiles.clone(),
                    self.registry.clone(),
                    crate::sandbox::runtime_capabilities(self.adapter.capabilities()),
                )
                .with_connections(prerequisite),
            },
            MongoBindingCredentials::new(self.store.clone(), self.custody.clone()),
            BindingPolicy {
                provider: AgentProvider::default(),
                supported_model_api: "responses".into(),
                bounds: BOUNDS,
                sandbox: Arc::new(self.policy.clone()),
            },
        )
    }

    pub(super) async fn assert_bootstrap_target(
        &self,
        reservation: &ProviderBinding,
        provisioned: &Sandbox,
        bootstrap: &layer3_adapter::wire::v4::BootstrapRuntimeRequest,
    ) -> (RuntimeHandle, RuntimeIdentity) {
        let sandbox_id = &reservation.sandbox_id;
        let environment = reservation.profile.environment.as_ref().unwrap();
        assert_eq!(
            bootstrap.request.default_workspace.workspace_id,
            reservation.workspace_id.as_str(),
        );
        assert_eq!(
            bootstrap.request.default_workspace.name,
            environment.workspace.name
        );
        let workspace = self
            .store
            .get_workspace(&reservation.workspace_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(workspace.status, WorkspaceStatus::Ready);
        assert_eq!(&workspace.sandbox_id, sandbox_id);
        assert_eq!(workspace.profile.content, environment.workspace);
        let runtime = provisioned
            .runtime
            .as_ref()
            .expect("expected a bound runtime");
        assert_eq!(runtime.runtime_id, native_provider::NATIVE_HANDLE);
        let handle = RuntimeHandle::new(&runtime.runtime_id);
        let status = self.adapter.runtime_status(&handle).await.unwrap();
        assert_eq!(status.sandbox_id, sandbox_id.as_str());
        assert_eq!(runtime.provision_generation, Some(status.generation));
        assert_eq!(runtime.boot_id.as_deref(), Some(status.boot_id.as_str()));
        assert_eq!(
            status.home_identity,
            provisioned
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
        );
        let receiver = RuntimeIdentity {
            sandbox_id: status.sandbox_id,
            generation: status.generation,
            home_identity: status.home_identity,
            boot_id: status.boot_id,
        };
        (handle, receiver)
    }

    pub(super) async fn assert_non_native_retirement_refused(
        &self,
        service: &BindingService,
        binding: &ProviderBinding,
    ) {
        let id = &binding.sandbox_id;
        let sandboxes = self.database.collection::<Document>("sandboxes");
        let filter = doc! {"_id": id.as_str()};
        let parent = self.stored(id).await;
        let runtime = parent.runtime.as_ref().unwrap();
        let before = sandboxes.find_one(filter.clone()).await.unwrap().unwrap();
        let custody = self.retained(id).await;
        let events = self.store.sandbox_events(id, 0, 100).await.unwrap();
        let debt = self.database.collection::<Document>("outbox_debts");
        let debt_filter = doc! {"sandbox_id": id.as_str()};
        let debt_count = debt.count_documents(debt_filter.clone()).await.unwrap();

        // Model a historical hosted runtime with the same retained Home.
        assert_eq!(
            sandboxes
                .update_one(
                    filter.clone(),
                    doc! {"$set": {"record.runtime.runtime_id": "runtime-hosted"}},
                )
                .await
                .unwrap()
                .modified_count,
            1
        );
        let incompatible = sandboxes.find_one(filter.clone()).await.unwrap().unwrap();
        let result = service.reconcile_binding(binding).await;
        assert!(
            matches!(result, Err(BindingError::Unavailable(ref detail))
                if detail.contains("original home obligations are not fully covered")),
            "incompatible hosted runtime must be refused by the retirement seal: {result:?}"
        );
        assert_eq!(
            sandboxes.find_one(filter.clone()).await.unwrap(),
            Some(incompatible)
        );
        assert_eq!(
            self.store
                .binding(&binding.binding_id)
                .await
                .unwrap()
                .as_ref(),
            Some(binding)
        );
        let retained = self.retained(id).await;
        assert_eq!(retained.len(), custody.len());
        for (material, original) in retained.iter().zip(custody) {
            assert_eq!(material.authority, original.authority);
            assert!(material.value.expose() == original.value.expose());
        }
        assert_eq!(self.store.sandbox_events(id, 0, 100).await.unwrap(), events);
        assert_eq!(debt.count_documents(debt_filter).await.unwrap(), debt_count);
        assert_eq!(
            sandboxes
                .update_one(
                    filter.clone(),
                    doc! {"$set": {"record.runtime.runtime_id": &runtime.runtime_id}},
                )
                .await
                .unwrap()
                .modified_count,
            1
        );
        assert_eq!(sandboxes.find_one(filter).await.unwrap(), Some(before));
    }

    pub(super) async fn settle_retirement_home(&self, sandbox: &Sandbox) {
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap();
        let lease = sandbox.in_flight_operation().unwrap();
        assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
        let outbox = self.store.outbox_debts();
        let now = DateTime::now().timestamp_millis();
        let due = outbox
            .due_in(&[sandbox_shard_id(sandbox.id.as_str())], now, 2)
            .await
            .unwrap();
        let [debt] = due.as_slice() else {
            panic!("expected the original native Home release debt");
        };
        let DebtPayload::Home(target) = &debt.payload else {
            panic!("expected one confirmed native Home");
        };
        assert_eq!(debt.origin_fence, Some(lease.op_fence));
        assert_eq!(debt.owner_id, sandbox.owner);
        assert_eq!(target.home, home.request);
        assert_eq!(target.receipt.as_ref(), Some(&home.receipt));
        let ClaimOutcome::Claimed(claim) = outbox
            .claim_in(debt, MEMBER, now, now + 30_000)
            .await
            .unwrap()
        else {
            panic!("expected a current native Home debt claim");
        };
        let release = HomeRelease::new(
            self.adapter.clone(),
            Arc::new(StoredHomeAuthority::new(outbox.clone())),
        );
        let current = || DateTime::now().timestamp_millis() < claim.expires_at_ms;
        let settlement = settle_claimed_home(&release, debt, &claim, &current)
            .await
            .unwrap();
        assert_eq!(
            outbox
                .finish_claim(&claim, settlement, DateTime::now().timestamp_millis())
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
        assert!(self.adapter.runtime_inventory().await.unwrap().is_empty());
    }

    pub(super) async fn stored(&self, id: &SandboxId) -> Sandbox {
        self.store.get_sandbox(id).await.unwrap().unwrap()
    }

    pub(super) async fn retained(&self, id: &SandboxId) -> Vec<CredentialMaterial> {
        self.custody.list(id).await.unwrap()
    }
}

struct Receiver {
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    challenges: Mutex<BTreeMap<RuntimeHandle, SandboxOwnerChallenge>>,
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for Receiver {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        _startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        let status = self
            .adapter
            .runtime_status(handle)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        if owner.runtime.sandbox_id != status.sandbox_id
            || owner.runtime.generation != status.generation
            || owner.runtime.home_identity != status.home_identity
            || owner.runtime.boot_id != status.boot_id
        {
            return Err(SandboxStoreError::Conflict);
        }
        let challenge = SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: uuid::Uuid::new_v4().simple().to_string(),
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        };
        self.challenges
            .lock()
            .unwrap()
            .insert(handle.clone(), challenge.clone());
        Ok(challenge)
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        let challenge = self.challenges.lock().unwrap().remove(handle);
        let challenge = challenge
            .filter(|challenge| {
                challenge.owner == confirmation.owner && challenge.nonce == confirmation.nonce
            })
            .ok_or(SandboxStoreError::Conflict)?;
        Ok(SandboxOwnerAcknowledgement {
            owner: challenge.owner,
        })
    }
}
