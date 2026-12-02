use super::super::*;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::credential::tests::RoutedCredentialProvider;
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::sandbox::funding::NoopFundingAdapter;
use crate::sandbox::native_image_update::NativeImageUpdate;
use crate::sandbox::scoped_sandbox_effects::{RetainedSandboxEffects, SandboxReceiver};
use crate::sandbox::worker::fenced_timeout::{OperationContext, QuiescenceTarget};
use crate::sandbox::worker::SandboxReceiverCustody;
use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture as MongoFixture, LeaseTiming};
use crate::store::{
    DefaultProfileSpec, MongoProfileStore, MongoSandboxCredentialStore, MongoSandboxStore,
};
use layer2_core::agent_ownership::WorkScope;
use layer2_core::profiles::ThinkingEffort;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use layer2_core::sandbox::SandboxCredentialSource;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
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
        let receiver = Arc::new(Receiver {
            store: self.store.clone(),
            adapter: adapter.clone(),
        });
        worker
            .install_scoped_operations(
                self.store.clone(),
                SandboxReceiver(receiver),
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
        use layer2_core::sandbox::store::WorktreeStore;
        // Use the existing typed provider setup to obtain its real conversation
        // and Worktree receipts, then persist the represented topology in Mongo.
        self.provider.harness.adapter = self.adapter(&runtime_image());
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
        self.store.create_worktree(worktree).await.unwrap();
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
        self.mongo
            .client
            .database(&self.mongo.rows.namespace().db)
            .drop()
            .await
            .unwrap();
    }
}

struct Receiver {
    store: Arc<MongoSandboxStore>,
    adapter: Arc<dyn SandboxAdapter>,
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for Receiver {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        if scope.member_instance_id != claim.lease.owner_member {
            return Ok(None);
        }
        let expected = match claim.lease.op_kind {
            MajorOpKind::ProvisionSandbox => {
                let Some(parent) = self.store.read_executing_create(claim).await? else {
                    return Ok(None);
                };
                let Some(binding) = parent.runtime.as_ref() else {
                    return Ok(None);
                };
                let Some(boot_id) = binding.boot_id.as_ref() else {
                    return Ok(None);
                };
                let Some(home) = parent.lifecycle.home.and_then(|home| home.attachment()) else {
                    return Ok(None);
                };
                (
                    binding.runtime_id.clone(),
                    RuntimeIdentity {
                        sandbox_id: claim.sandbox_id.to_string(),
                        generation: claim.runtime_generation,
                        home_identity: home.identity().unwrap(),
                        boot_id: boot_id.clone(),
                    },
                )
            }
            MajorOpKind::PauseSandbox => {
                let QuiescenceTarget::RetainedRuntime {
                    runtime_id,
                    boot_id,
                    home_identity,
                } = &claim.quiescence_target
                else {
                    return Ok(None);
                };
                (
                    runtime_id.clone(),
                    RuntimeIdentity {
                        sandbox_id: claim.sandbox_id.to_string(),
                        generation: claim.runtime_generation,
                        home_identity: home_identity.clone(),
                        boot_id: boot_id.clone(),
                    },
                )
            }
            MajorOpKind::ReviveSandbox => {
                let Some(dispatch) = self.store.read_revive_receiver_dispatch(claim).await? else {
                    return Ok(None);
                };
                (
                    dispatch.runtime_id,
                    RuntimeIdentity {
                        sandbox_id: claim.sandbox_id.to_string(),
                        generation: claim.runtime_generation,
                        home_identity: dispatch.home_identity,
                        boot_id: dispatch.boot_id,
                    },
                )
            }
            MajorOpKind::UpdateSandboxImage => {
                let Some(dispatch) = self
                    .store
                    .read_image_update_receiver_dispatch(claim)
                    .await?
                else {
                    return Ok(None);
                };
                (dispatch.runtime_id, dispatch.receiver)
            }
            _ => return Ok(None),
        };
        let handle = RuntimeHandle::new(&expected.0);
        let Ok(status) = self.adapter.runtime_status(&handle).await else {
            return Ok(None);
        };
        if status.sandbox_id != expected.1.sandbox_id
            || status.generation != expected.1.generation
            || status.home_identity != expected.1.home_identity
            || status.boot_id != expected.1.boot_id
        {
            return Ok(None);
        }
        Ok(Some(SandboxOperationAuthority::Receiver(
            ConfirmedSandboxReceiver {
                handle,
                acknowledgement: SandboxOwnerAcknowledgement {
                    owner: SandboxTransportOwner {
                        protocol: OWNER_PROTOCOL_VERSION,
                        runtime: expected.1,
                        epoch: claim.owner_epoch,
                        instance_id: claim.lease.owner_member.clone(),
                    },
                },
                valid_until: tokio::time::Instant::now() + Duration::from_secs(1),
            },
        )))
    }
}
