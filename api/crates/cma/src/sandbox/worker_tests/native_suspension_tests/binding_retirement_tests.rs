use super::*;
use crate::outbox::{
    authority::StoredHomeAuthority,
    home::{tests::settle_claimed_home, HomeRelease},
};
use crate::sandbox::{
    agent_worker::{
        support::effects::ScopedAgentOperations, AgentWorker, AgentWorkerConfig,
        AgentWorkerDependencies,
    },
    workspace_worker::{WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies},
};
use crate::store::{
    outbox_debts::{ClaimOutcome, DebtPayload, WriteDisposition},
    MongoBindingCredentials, MongoProfileStore, MongoSandboxStore,
};
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, PROTOCOL_VERSION};
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::binding::*;
use layer2_core::sandbox::store::{
    AgentControlStore, AgentControlStoreError, AgentControlTarget, AgentLogStore, AgentStopRequest,
};
use layer2_core::sandbox::{
    AgentLogKind, AgentService, AgentStopReason, FixedSandboxCredentialPrerequisite,
    WorkspaceService,
};
use layer2_core::{sandbox_shard_id, Caller, Capability, OutboxStatus};
use layer3_adapter::agent_sandbox::{NativePoolClaim, NativePoolControl};
use layer3_adapter::hosted::HostedBackend;
use layer3_adapter::HomeVolumeStore;
use mongodb::bson::{doc, DateTime, Document};
use serde_json::json;

#[path = "binding_retirement_tests/home_cleanup.rs"]
mod home_cleanup;
use home_cleanup::settle_binding_home;

const MEMBER: &str = "fixture-member";
const IMAGE_DEPLOYMENT: &str = "test";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn paused_binding_delete_removes_retained_runtime_without_reopening_agent() {
    for (revive_first, historical_stop) in [(false, false), (true, false), (false, true)] {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let store = store.enable_agent_ownership(MEMBER.into()).await.unwrap();
        let fixture = FencedNativeFixture::with_store(database, store, Vec::new()).await;
        let store = &fixture.store;
        let adapter = fixture.adapter(&runtime_image());
        let (bindings, agent_worker) = binding_workers(&fixture, adapter.clone()).await;
        let workspace_worker = WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: store.clone(),
                adapter: adapter.clone(),
            },
            WorkspaceWorkerConfig::new(MEMBER, IMAGE_DEPLOYMENT).with_replicas(true),
        );
        let caller = Caller::new(
            SubjectId::new("manager"),
            Authorization::new([
                Capability::ManageGatewayRecords,
                Capability::ManageProviderBindings,
            ]),
        );
        let profile = json!({"schema_version":1,"metadata":{"name":"paused-binding","owner":{"kind":"human","subject":"owner"},"provider":"cma_codex"},
            "model":{"access":"managed","service":AgentProvider::default().connection_services().managed,"api_type":"responses","model":"test","thinking_effort":"medium"},
            "permission":{"action_mode":"guarded"},"context":{},"environment":{"size":{"cpu_cores":1,"memory_gib":2},"workspace":{"type":"directory","name":"project"}}});
        let digest = format!("sha256:{}", content_digest(&profile).unwrap());
        let key =
            ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
        let binding = bindings
            .put(&caller, "paused-binding", profile, &digest, &key)
            .await
            .unwrap();
        bindings.reconcile(20).await.unwrap();
        let active = fixture
            .drive(&binding.sandbox_id, SandboxStatus::Active, &runtime_image())
            .await;
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                bindings.reconcile(20).await.unwrap();
                workspace_worker.run_due(SystemTime::now()).await.unwrap();
                if bindings
                    .read(&caller, "paused-binding")
                    .await
                    .unwrap()
                    .state
                    == BindingState::Ready
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("Binding must become Ready through its numbered Workspace");
        let (conversation, _) = bindings
            .ensure_conversation(&caller, "paused-binding", "paused-conversation")
            .await
            .unwrap();
        let ready = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                bindings.reconcile(20).await.unwrap();
                agent_worker
                    .run_one(&conversation.agent_id, SystemTime::now())
                    .await
                    .unwrap();
                let current = store
                    .get_agent(&conversation.agent_id)
                    .await
                    .unwrap()
                    .unwrap();
                if current.status == AgentStatus::Ready && current.work.is_settled() {
                    break current;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("Binding Agent must open and settle under numbered ownership");
        assert!(ready.conversation.conversation_id.is_some());

        let paused = fixture.pause(&active).await;
        let mut agent = store
            .get_agent(&conversation.agent_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(agent.status, AgentStatus::Paused);
        assert!(agent.stop_reason.is_none() && agent.requested_stop_reason.is_none());
        assert_eq!(
            agent.conversation.conversation_id,
            ready.conversation.conversation_id
        );
        assert!(paused.runtime.is_none());
        assert_eq!(
            paused.lifecycle.suspended_runtime.as_deref(),
            active.runtime.as_ref()
        );
        let original_home = active.lifecycle.home.as_ref().expect("active native home");
        let retained_home = paused
            .lifecycle
            .home
            .as_ref()
            .expect("retained native home");
        assert_eq!(retained_home.request, original_home.request);
        assert_eq!(retained_home.receipt, original_home.receipt);
        assert!(!retained_home.released);
        let receiver_calls_before = fixture.provider.backend.agent_receiver_calls();
        assert!(receiver_calls_before
            .iter()
            .any(|call| call == "agent-receiver:open"));
        assert!(receiver_calls_before
            .iter()
            .any(|call| call == "agent-receiver:attach"));

        let agents = fixture.database().collection::<Document>("agents");
        if historical_stop {
            // Model the reason already persisted by the preceding release.
            // Current admission must not be used to manufacture that history.
            let revision = agent.revision;
            agent.revision += 1;
            agent.stop_reason = Some(AgentStopReason::BindingRetired);
            store.save_agent(revision, agent.clone()).await.unwrap();
            assert_eq!(
                store.get_agent(&agent.id).await.unwrap(),
                Some(agent.clone())
            );
        }
        let before_stop = agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let old_log = store.agent_log(&agent.id, 0, 100).await.unwrap();
        assert_eq!(
            store
                .schedule_agent_stop(AgentStopRequest {
                    target: AgentControlTarget::from(&agent),
                    reason: AgentStopReason::BindingRetired,
                    requested_at: layer2_core::now_rfc3339(),
                })
                .await
                .unwrap_err(),
            AgentControlStoreError::StatusConflict {
                status: AgentStatus::Paused
            }
        );
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(
            agents
                .find_one(doc! {"_id": agent.id.as_str()})
                .await
                .unwrap(),
            Some(before_stop)
        );
        assert_eq!(store.agent_log(&agent.id, 0, 100).await.unwrap(), old_log);

        let revive = || {
            SandboxLifecycleCommand::revive(
                paused.id.clone(),
                paused.owner.clone(),
                layer2_core::now_rfc3339(),
                SandboxReviveCause::ExplicitRequest,
            )
        };
        if revive_first {
            let admitted = store.schedule_sandbox_lifecycle(revive()).await.unwrap();
            let layer2_core::sandbox::store::SandboxLifecycleCommandResult::Accepted(outcome) =
                admitted
            else {
                panic!("expected Revive admission before the competing Binding retirement");
            };
            assert_eq!(outcome.sandbox.status, SandboxStatus::Reviving);
        }
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        bindings.retire(&caller, "paused-binding").await.unwrap();
        bindings.reconcile(20).await.unwrap();
        let sealed = fixture.stored(&binding.sandbox_id).await;
        assert_eq!(sealed.status, SandboxStatus::Retiring);
        assert_eq!(sealed.lifecycle.home, paused.lifecycle.home);
        let retire = sealed.in_flight_operation().unwrap();
        assert_eq!(retire.op_kind, MajorOpKind::RetireSandbox);
        let deleted = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert_eq!(deleted.operation_fence(), agent.operation_fence() + 1);
        assert_eq!(deleted.stop_reason, agent.stop_reason);
        assert_eq!(
            deleted.conversation.conversation_id,
            agent.conversation.conversation_id
        );
        assert_eq!(deleted.work.receipts, agent.work.receipts);
        let child_row = agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let child_lease = child_row.get_document("op_lease").unwrap();
        assert_eq!(child_lease.get_str("op_id").unwrap(), retire.op_id);
        let fence = i64::try_from(deleted.operation_fence()).unwrap();
        assert_eq!(child_lease.get_i64("op_fence").unwrap(), fence);
        assert_eq!(
            child_row.get_document("agent_settled_operation").unwrap(),
            &doc! {
                "operation_id": &retire.op_id,
                "op_fence": fence,
                "observation_generation": i64::try_from(deleted.revision).unwrap(),
            }
        );
        let retired_log = store.agent_log(&agent.id, 0, 100).await.unwrap();
        assert_eq!(&retired_log[..old_log.len()], old_log.as_slice());
        assert!(
            matches!(&retired_log[old_log.len()..], [transition, terminal]
            if matches!(transition.kind, AgentLogKind::StatusChanged { from: AgentStatus::Paused, to: AgentStatus::Deleted })
                && matches!(terminal.kind, AgentLogKind::Deleted))
        );
        assert!(matches!(
            store.schedule_sandbox_lifecycle(revive()).await.unwrap(),
            layer2_core::sandbox::store::SandboxLifecycleCommandResult::NotEligible(_)
        ));
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(deleted.clone())
        );
        assert_eq!(
            store.agent_log(&agent.id, 0, 100).await.unwrap(),
            retired_log
        );

        let worker = fixture.worker(&runtime_image());
        worker.install_sealed_retirements(store.clone()).unwrap();
        worker.run_due(SystemTime::now()).await.unwrap();
        assert_eq!(
            fixture.stored(&binding.sandbox_id).await.status,
            SandboxStatus::Retiring
        );
        settle_binding_home(&fixture, &paused, &sealed, adapter.clone()).await;

        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                worker.run_due(SystemTime::now()).await.unwrap();
                bindings.reconcile(20).await.unwrap();
                agent_worker
                    .run_one(&agent.id, SystemTime::now())
                    .await
                    .unwrap();
                if bindings.read(&caller, "paused-binding").await.unwrap().work == BindingWork::Idle
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("Binding must finish after exact Home compensation");
        let terminal = bindings.read(&caller, "paused-binding").await.unwrap();
        assert_eq!(terminal.state, BindingState::Retired);
        assert_eq!(terminal.work, BindingWork::Idle);
        let retired = fixture.stored(&binding.sandbox_id).await;
        assert_eq!(retired.status, SandboxStatus::Retired);
        let released_home = retired
            .lifecycle
            .home
            .as_ref()
            .expect("retired home history");
        assert_eq!(released_home.request, retained_home.request);
        assert_eq!(released_home.receipt, retained_home.receipt);
        assert!(released_home.released);
        let deleted = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert_eq!(deleted.stop_reason, agent.stop_reason);
        if historical_stop {
            assert_eq!(deleted.stop_reason, Some(AgentStopReason::BindingRetired));
        }
        assert_eq!(
            deleted.conversation.conversation_id,
            agent.conversation.conversation_id
        );
        assert_eq!(deleted.work.receipts, agent.work.receipts);
        assert!(adapter.runtime_inventory().await.unwrap().is_empty());
        assert_eq!(
            fixture.provider.backend.agent_receiver_calls(),
            receiver_calls_before,
            "retiring a suspended Binding must leave its parked receiver untouched"
        );
        assert_eq!(
            fixture
                .provider
                .backend
                .calls
                .snapshot()
                .iter()
                .filter(|call| *call == "create")
                .count(),
            1
        );
        fixture.finish().await;
    }
}

pub(super) async fn binding_workers(
    fixture: &FencedNativeFixture,
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
) -> (Arc<BindingService>, Arc<AgentWorker>) {
    let store = &fixture.store;
    let database = fixture.database();
    let profiles = Arc::new(
        MongoProfileStore::open(database.client(), database.name())
            .await
            .unwrap(),
    );
    let policy = Arc::new(fixture.provider.harness.policy.clone());
    let registry = Arc::new(LiveAgentRegistry::default());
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
    registry.install_ownership(ownership.clone());
    let prerequisite = Arc::new(FixedSandboxCredentialPrerequisite::SetupRequired);
    let resources = BindingResources {
        sandboxes: SandboxService::new(
            store.clone(),
            profiles.clone(),
            (*policy).clone(),
            prerequisite.clone(),
        ),
        workspaces: WorkspaceService::new(store.clone(), profiles.clone())
            .with_connections(prerequisite.clone()),
        agents: AgentService::new(
            store.clone(),
            profiles,
            registry.clone(),
            crate::sandbox::runtime_capabilities(adapter.capabilities()),
        )
        .with_connections(prerequisite),
    };
    let service = BindingService::new(
        store.clone(),
        resources,
        MongoBindingCredentials::new(store.clone(), fixture.credential_custody()),
        BindingPolicy {
            provider: AgentProvider::default(),
            supported_model_api: "responses".into(),
            bounds: ProfileCapacityBounds {
                min_cpu_millis: 250,
                max_cpu_millis: 8_000,
                min_memory_mib: 512,
                max_memory_mib: 16_384,
            },
            sandbox: policy,
        },
    );
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter,
            skills: Arc::new(crate::sandbox::agent_skills::EmptyAgentSkillResolver),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
            registry,
        },
        AgentWorkerConfig::new(MEMBER, IMAGE_DEPLOYMENT).with_ownership(Some(ownership)),
    );
    worker
        .install_scoped_operations(
            ScopedAgentOperations {
                controls: worker.mongo_controls(store.clone()),
                connections: worker.scoped_connections(store.clone()),
            },
            store.scoped_agent_startup_writes().unwrap(),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    (service, worker)
}
