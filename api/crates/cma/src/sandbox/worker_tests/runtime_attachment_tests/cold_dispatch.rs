use layer2_core::profiles::PublicValueTestScanner;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::agent_ownership::WorkScope;
use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{
    SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore, SandboxStoreError,
};
use layer3_adapter::{
    AdapterCapabilities, HomeVolumeRequest, HomeVolumeStore, ResourceReading, RuntimeHandle,
    RuntimeProvisionRequest, SandboxAdapter, SandboxSpec,
};
use mongodb::bson::{self, doc, Document};

use super::fenced_rollback::{reopen, routing, unused_revive_effects};
use crate::agent_manager::takeover::SandboxOperationAuthority;
use crate::sandbox::funding::NoopFundingAdapter;
use crate::sandbox::native_image_update::NativeImageUpdate;
use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};
use crate::sandbox::worker::{SandboxReceiverCustody, SandboxWorker, SandboxWorkerConfig};
use crate::sandbox::worker_tests::base_creation::{
    ColdAllocationFault, ColdAllocationInterruption,
};
use crate::sandbox::worker_tests::harness::{
    fenced_mongo::{Fixture, LeaseTiming},
    Harness,
};
use crate::store::{DefaultProfileSpec, MongoProfileStore, MongoSandboxStore};

#[path = "cold_replay_tests.rs"]
mod cold_replay_tests;
pub(in crate::sandbox::worker_tests) use cold_replay_tests::assert_cold_allocation_reconciled;

struct AllocationCounter {
    fault: Option<Arc<ColdAllocationFault>>,
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for AllocationCounter {
    fn capabilities(&self) -> AdapterCapabilities {
        self.adapter.capabilities()
    }

    fn home_volumes(&self) -> Option<&dyn HomeVolumeStore> {
        self.adapter.home_volumes()
    }

    async fn reserve_home_request(
        &self,
        runtime: &RuntimeProvisionRequest,
        home: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeRequest> {
        let mut request = self.adapter.reserve_home_request(runtime, home).await?;
        if self.fault.is_some() && request.scope.is_none() {
            request.scope = self
                .adapter
                .home_volumes()
                .and_then(|store| store.allocation_scope());
        }
        Ok(request)
    }

    async fn provision(&self, spec: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.adapter.provision(spec).await
    }

    async fn provision_runtime(
        &self,
        request: &RuntimeProvisionRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let effect = self.adapter.provision_runtime(request);
        match &self.fault {
            Some(fault) => fault.provision(request, effect).await,
            None => effect.await,
        }
    }

    async fn runtime_status(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeStatus> {
        self.adapter.runtime_status(handle).await
    }

    async fn inspect_runtime_after(
        &self,
        request: &layer3_adapter::RuntimeAdoptionRequest,
        admission: &layer3_adapter::InspectionAdmission,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeInspection>> {
        self.adapter.inspect_runtime_after(request, admission).await
    }

    async fn bootstrap_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::wire::v4::BootstrapRuntimeRequest,
    ) -> layer3_adapter::Result<layer3_adapter::wire::v4::BootstrapRuntimeResponse> {
        self.adapter.bootstrap_runtime(handle, request).await
    }

    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &layer3_adapter::AgentOpenRequest,
        retained_settings: layer3_adapter::RetainedAgentSettings,
        conversation_id: &str,
        updates: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        self.adapter
            .reconnect_agent(
                handle,
                authority_fence,
                request,
                retained_settings,
                conversation_id,
                updates,
            )
            .await
    }

    async fn resources(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        self.adapter.resources(handle).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.adapter.teardown(handle).await
    }
}

#[derive(Clone)]
struct NoReceiver {
    store: MongoSandboxStore,
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for NoReceiver {
    async fn confirm_operation(
        &self,
        _: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        if self.store.confirm_unbound_cold_create(claim).await? {
            return Ok(Some(SandboxOperationAuthority::UndispatchedCreate {
                valid_until: tokio::time::Instant::now() + Duration::from_secs(3),
            }));
        }
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(None)
    }
}

impl NoReceiver {
    fn new(store: MongoSandboxStore) -> Self {
        Self {
            store,
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }
}

async fn sandbox_row(fixture: &Fixture) -> Document {
    fixture
        .rows
        .find_one(doc! { "_id": fixture.ctx.resource_id() })
        .await
        .unwrap()
        .unwrap()
}

async fn admit_cold_fixture(sandbox: layer2_core::sandbox::Sandbox) -> Fixture {
    let mut fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
    fixture
        .rows
        .delete_one(doc! { "_id": fixture.ctx.resource_id() })
        .await
        .unwrap();
    let name = sandbox.name.clone();
    let id = sandbox.id.clone();
    let shard = layer2_core::sandbox_shard_id(id.as_str());
    let store = Arc::new(fixture.store.clone());
    let profiles = MongoProfileStore::open(&fixture.client, &fixture.rows.namespace().db)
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
            &PublicValueTestScanner([]),
        )
        .await
        .unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    store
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
    fixture.ctx = store
        .read_admitted_sandbox_operation(&id, shard)
        .await
        .unwrap()
        .unwrap();
    fixture
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FirstSweep {
    AfterDeadline,
    RestartFromRollback,
    RecordedDispatch,
}

pub(in crate::sandbox::worker_tests) async fn assert_expired_cold_create_uses_exact_local_rollback_authority(
) {
    for scenario in [
        FirstSweep::AfterDeadline,
        FirstSweep::RestartFromRollback,
        FirstSweep::RecordedDispatch,
    ] {
        let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
        let mut sandbox = harness.create().await;
        sandbox.name = "cold-rollback".into();
        let mut fixture = admit_cold_fixture(sandbox).await;
        let id = fixture.ctx.sandbox_id.clone();
        let store = fixture.store.clone();
        let mut claim = fixture.ctx.clone();
        assert!(claim.owner_epoch > 0);
        if scenario == FirstSweep::RecordedDispatch {
            assert_eq!(
                store.begin_cold_create_allocation(&claim).await.unwrap(),
                cma_am_mongo_primitives::guarded::TransitionOutcome::Applied,
            );
        }
        let phases = store.sandbox_phases("provisioning");
        let now = phases.server_time_ms().await.unwrap();
        claim.lease.deadline_at_ms = now - 2_000;
        claim.lease.lease_until_ms = if scenario == FirstSweep::RestartFromRollback {
            now + 5_000
        } else {
            now - 1_000
        };
        fixture
            .rows
            .update_one(
                doc! { "_id": id.as_str() },
                doc! { "$set": { "op_lease": bson::serialize_to_document(&claim.lease).unwrap() } },
            )
            .await
            .unwrap();
        if scenario == FirstSweep::RestartFromRollback {
            assert_eq!(
                phases
                    .mark_fencing_rollback(&claim, Some(RollbackCause::Deadline))
                    .await
                    .unwrap(),
                Confirmed::Applied(RollbackCause::Deadline)
            );
        }
        fixture.ctx = claim;
        if scenario == FirstSweep::RestartFromRollback {
            fixture = reopen(&fixture).await;
        }
        let store = Arc::new(fixture.store.clone());
        let member = &fixture.ctx.lease.owner_member;
        let (_, dispatch) = routing(&fixture, member);
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let adapter = Arc::new(AllocationCounter {
            fault: None,
            adapter: harness.adapter.clone(),
            calls: AtomicUsize::new(0),
        });
        let worker = SandboxWorker::new(
            harness.worker_dependencies(
                store.clone(),
                adapter.clone(),
                harness.credentials.clone(),
            ),
            SandboxWorkerConfig::new(
                member,
                "fixture",
                super::runtime_image(),
                harness.policy.clone(),
            ),
        );
        let receiver = NoReceiver::new(fixture.store.clone());
        worker
            .install_scoped_operations(
                store.clone(),
                receiver.clone(),
                RetainedSandboxEffects {
                    worker: Arc::downgrade(&worker),
                    store: store.clone(),
                    managed_credentials: None,
                    credential_store: custody.clone(),
                    image_update: NativeImageUpdate::new(
                        store.clone(),
                        adapter.clone(),
                        Arc::new(NoopFundingAdapter),
                        harness.credentials.clone(),
                        custody,
                        "fixture".into(),
                    ),
                },
            )
            .unwrap();
        let dispatched = scenario == FirstSweep::RecordedDispatch;
        let before = sandbox_row(&fixture).await;
        assert_eq!(
            before.contains_key("op_create_allocation_dispatch"),
            dispatched
        );
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &dispatch)
                .await
                .unwrap(),
            usize::from(!dispatched),
            "{scenario:?}"
        );
        let row = sandbox_row(&fixture).await;
        assert_eq!(receiver.calls(), usize::from(dispatched), "{scenario:?}");
        assert_eq!(adapter.calls.load(Ordering::Relaxed), 0, "{scenario:?}");
        assert!(harness.backend.requests().await.is_empty(), "{scenario:?}");
        assert_eq!(row.get_str("op_rollback_cause").unwrap(), "deadline");
        let lease = fixture.read_lease().await;
        assert_eq!(lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(lease.deadline_at_ms, fixture.ctx.lease.deadline_at_ms);
        assert_eq!(lease.effect_keys(id.as_str()), fixture.ctx.keys());
        if dispatched {
            assert_eq!(row.get_str("status").unwrap(), "provisioning");
            assert_eq!(
                row.get("op_create_allocation_dispatch"),
                before.get("op_create_allocation_dispatch"),
            );
            assert!(!row.contains_key("op_terminal_result"));
        } else {
            assert_eq!(row.get_str("status").unwrap(), "failed");
            assert_eq!(
                row.get_str("op_committed_phase").unwrap(),
                "fencing_rollback"
            );
            assert!(row.get_bool("owner_slot_released").unwrap());
            assert!(row.get_bool("op_create_no_home").unwrap());
            assert!(row.contains_key("op_terminal_result"));
        }
        fixture.drop_database().await;
    }
}

pub(in crate::sandbox::worker_tests) async fn assert_zero_epoch_predecessor_cannot_advance_sandbox_custody(
) {
    for foreign in [false, true] {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ExpiredLease).await;
        fixture
            .rows
            .update_one(
                doc! { "_id": fixture.ctx.resource_id() },
                doc! { "$set": { "owner_epoch": 0_i64 } },
            )
            .await
            .unwrap();
        let member = if foreign {
            "fixture-successor"
        } else {
            &fixture.ctx.lease.owner_member
        };
        let (_, dispatch) = routing(&fixture, member);
        let worker = fixture.worker_for(member).await;
        let receiver = NoReceiver::new(fixture.store.clone());
        worker
            .install_scoped_operations(
                Arc::new(fixture.store.clone()),
                receiver.clone(),
                unused_revive_effects(&fixture),
            )
            .unwrap();
        let before = sandbox_row(&fixture).await;
        assert!(matches!(
            worker.run_due_in(SystemTime::now(), &dispatch).await,
            Err(SandboxStoreError::Corrupt(detail))
                if detail == "invalid BSON Sandbox owner epoch"
        ));
        assert_eq!(receiver.calls(), 0);
        assert_eq!(sandbox_row(&fixture).await, before);
        fixture.drop_database().await;
    }
}
