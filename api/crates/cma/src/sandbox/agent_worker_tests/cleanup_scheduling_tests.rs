use super::*;
use layer2_core::sandbox::store::AgentStopRequest;

use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::agent_worker::support::effects::{
    AgentOperationClaim, ScopedAgentConnections, ScopedAgentOperations,
};
use crate::sandbox::agent_worker::support::lifecycle_failure::AgentStartupWrites;
use crate::sandbox::agent_worker::{ConnectionSweep, ScheduleOutcome};
use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};
use crate::store::agent_log_segments::startup_failure::{
    tests::configure_funding, MongoAgentStartupCustody,
};
use crate::store::{agent_ownership::MongoAgentOwnership, MongoSandboxStore};
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, PROTOCOL_VERSION};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupReady, SandboxStoreError};
use layer3_adapter::hosted::HostedBackend;
use mongodb::{
    bson::{doc, Document},
    Client,
};

type WrapBackend = Box<dyn FnOnce(InMemoryHostedBackend) -> Arc<dyn HostedBackend>>;

pub(super) struct ScopedDeleteFixture {
    pub(super) database: mongodb::Database,
    pub(super) harness: Harness<MongoSandboxStore>,
    worker: Arc<AgentWorker>,
    routing: DispatchRouting,
    pub(super) coordinator: Arc<OwnershipCoordinator>,
    pub(super) attachments: Arc<ObservedAttachments>,
}

#[derive(Default)]
pub(super) struct ObservedAttachments(pub(super) AtomicUsize);

#[async_trait::async_trait]
impl ScopedAgentConnections for ObservedAttachments {
    async fn reconcile_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        Ok(0)
    }

    async fn reconcile_slice_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
        _: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        Ok(true)
    }

    async fn attach_ready(
        &self,
        _: &AgentOperationClaim,
        _: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

impl ScopedDeleteFixture {
    pub(super) async fn new() -> Self {
        Self::with_runtime(None).await
    }

    pub(super) async fn with_runtime(wrap: Option<WrapBackend>) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("C5b requires a disposable MongoDB replica set");
        let client = Client::with_uri_str(&uri).await.unwrap();
        Self::with_client(client, wrap).await
    }

    pub(super) async fn with_client(client: Client, wrap: Option<WrapBackend>) -> Self {
        const MEMBER: &str = "fixture-member";
        let name = format!("c5b_delete_{}", uuid::Uuid::new_v4().simple());
        let database = client.database(&name);
        let ownership = Arc::new(MongoAgentOwnership::open(&client, &name).await.unwrap());
        let coordinator = OwnershipCoordinator::register(
            ownership.clone(),
            Member {
                instance_id: MEMBER.into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://fixture.invalid".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 8,
            },
        )
        .await
        .unwrap();
        let store = Arc::new(
            MongoSandboxStore::open(&client, &name)
                .await
                .unwrap()
                .enable_agent_ownership(MEMBER.into())
                .await
                .unwrap(),
        );
        let skills = Arc::new(EmptyAgentSkillResolver);
        let mut harness =
            Harness::with_store_services_home(store.clone(), skills.clone(), 2, None, true).await;
        harness.now = SystemTime::now();
        if let Some(wrap) = wrap {
            let sandbox = store
                .get_sandbox(&harness.workspace.sandbox_id)
                .await
                .unwrap()
                .unwrap();
            harness.adapter = Arc::new(skill_home::with_bound_home(
                CodexAdapter::new(wrap(harness.backend.clone()), CodexSandboxSpec::default()),
                sandbox.lifecycle.home.as_deref().unwrap(),
            ));
        }
        let worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: store.clone(),
                adapter: harness.adapter.clone(),
                skills,
                registry: harness.registry.clone(),
                updates: harness.updates.clone(),
                operations: AgentOperationService::new(store.clone(), harness.registry.clone()),
            },
            AgentWorkerConfig::new(MEMBER, DEPLOYMENT_ID).with_ownership(Some(coordinator.clone())),
        );
        let attachments = Arc::new(ObservedAttachments::default());
        let controls = worker.mongo_controls(store.clone());
        worker
            .install_scoped_operations(
                ScopedAgentOperations {
                    controls,
                    connections: attachments.clone(),
                },
                AgentStartupWrites::new(
                    client,
                    database.collection("agents"),
                    Arc::new(MongoAgentStartupCustody::new(store)),
                    ownership,
                ),
                layer3_adapter::codex::CodexConfig::default(),
            )
            .unwrap();
        Self {
            database,
            harness,
            worker,
            routing: DispatchRouting::fixture(),
            coordinator,
            attachments,
        }
    }

    pub(super) async fn row(&self, id: &AgentId) -> Document {
        self.database
            .collection("agents")
            .find_one(doc! {"_id": id.as_str()})
            .await
            .unwrap()
            .unwrap()
    }

    async fn admit_with_funded_prompt(&self, key: &str) -> Agent {
        configure_funding(&self.database, &self.harness.workspace.owner).await;
        self.harness
            .admit_with_first_message(key, Vec::new(), Some("first prompt"))
            .await
    }

    pub(super) async fn lease(&self, id: &AgentId) -> ActiveOpLease {
        let row = self.row(id).await;
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap()
    }

    pub(super) async fn candidate(&self, id: &AgentId) -> ScopedCandidate<AgentId> {
        let placement = self.routing.snapshot(tokio::time::Instant::now()).unwrap();
        self.worker
            .due_work_in(SystemTime::now(), 8, &placement.work_scope().unwrap())
            .await
            .unwrap()
            .into_iter()
            .find(|candidate| &candidate.id == id)
            .expect("the admitted operation must be discoverable")
    }

    pub(super) async fn run(&self, candidate: &ScopedCandidate<AgentId>) -> ScheduleOutcome {
        self.try_run(candidate).await.unwrap()
    }

    pub(super) async fn try_run(
        &self,
        candidate: &ScopedCandidate<AgentId>,
    ) -> Result<ScheduleOutcome, crate::sandbox::lifecycle_failure::LifecycleTaskFailure> {
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&candidate.id));
        self.try_run_attempt(candidate, &attempt).await
    }

    pub(super) async fn try_run_attempt(
        &self,
        candidate: &ScopedCandidate<AgentId>,
        attempt: &LifecycleAttempt,
    ) -> Result<ScheduleOutcome, crate::sandbox::lifecycle_failure::LifecycleTaskFailure> {
        self.worker
            .run_scheduled_outcome_in(candidate, SystemTime::now(), attempt, &self.routing)
            .await
    }
}

pub(super) async fn admit_stopped(fixture: &ScopedDeleteFixture, key: &str) -> Agent {
    let harness = &fixture.harness;
    let admitted = harness.admit(key, Vec::new()).await;
    let candidate = fixture.candidate(&admitted.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let stop = fixture.lease(&admitted.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&admitted.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(fixture.lease(&admitted.id).await.op_fence, stop.op_fence);
    let slot = AgentSlot::new(admitted.id.as_str());
    let runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(!runtime.agents.contains_key(&slot));
    assert!(runtime.homes.contains_key(&slot));
    assert_eq!(runtime.worktrees.len(), 1);
    stopped
}

pub(super) async fn admit_delete(fixture: &ScopedDeleteFixture, key: &str) -> Agent {
    let stopped = admit_stopped(fixture, key).await;
    let stop = fixture.lease(&stopped.id).await;
    let result = fixture
        .harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(result.id, stopped.id);
    let lease = fixture.lease(&result.id).await;
    assert_eq!(lease.op_kind, MajorOpKind::DeleteAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert!(lease.op_fence > stop.op_fence);
    assert_eq!(result.status, AgentStatus::Deleting);
    result
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cleanup_continuation_preserves_fresh_claims_and_exact_effect_order() {
    let fixture = ScopedDeleteFixture::new().await;
    let deleting = admit_delete(&fixture, "scheduled-cleanup").await;
    let admitted = fixture.lease(&deleting.id).await;
    let candidate = fixture.candidate(&deleting.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let terminal = fixture.harness.stored(&deleting.id).await;
    assert_eq!(terminal.status, AgentStatus::Deleted);
    assert!(terminal.work.is_settled());
    assert_eq!(
        fixture.lease(&deleting.id).await.op_fence,
        admitted.op_fence
    );
    let tree = fixture
        .harness
        .store
        .get_worktree(&deleting.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Removed);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    let runtime = fixture
        .harness
        .backend
        .snapshot(&fixture.harness.runtime)
        .await
        .unwrap();
    assert!(runtime.homes.is_empty());
    assert!(runtime.worktrees.is_empty());
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cleanup_continuation_recovers_lost_purge_reply_with_the_same_key() {
    use layer3_adapter::wire::v4::PurgeAgentSlotResponse;

    let fixture = ScopedDeleteFixture::new().await;
    let deleting = admit_delete(&fixture, "lost-purge-reply").await;
    let lease = fixture.lease(&deleting.id).await;
    let key = lease
        .effect_keys(deleting.id.as_str())
        .supervisor_operation_key("purge_agent_slot");
    let harness = &fixture.harness;
    harness
        .backend
        .lose_next_lifecycle_response(&harness.runtime, key.as_str());
    let candidate = fixture.candidate(&deleting.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(harness.stored(&deleting.id).await, deleting);
    let row = fixture.row(&deleting.id).await;
    assert!(!row.contains_key("agent_delete_finality"));
    let runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(runtime.homes.is_empty());
    assert!(runtime.worktrees.is_empty());
    // Simulate lease expiry after the receiver performed the uncertain effect.
    let result = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": deleting.id.as_str(), "op_lease.op_id": &lease.op_id},
            doc! {"$set": {"op_lease.lease_until_ms": 1i64}},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(
        harness.stored(&deleting.id).await.status,
        AgentStatus::Deleted
    );
    let settled = fixture.lease(&deleting.id).await;
    assert!(settled.op_fence > lease.op_fence);
    assert_eq!(settled.op_id, lease.op_id);
    assert_eq!(settled.originating_fence(), lease.originating_fence());
    let row = fixture.row(&deleting.id).await;
    let reply: PurgeAgentSlotResponse = mongodb::bson::deserialize_from_document(
        row.get_document("agent_delete_finality").unwrap().clone(),
    )
    .unwrap();
    assert_eq!(reply.receipt.rt_op_id, key.as_str());
    assert_eq!(reply.authority_fence, settled.op_fence);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cleanup_continuation_cannot_take_another_live_claim() {
    let fixture = ScopedDeleteFixture::new().await;
    let deleting = admit_delete(&fixture, "other-live-claim").await;
    let lease = fixture.lease(&deleting.id).await;
    let other_lease_until = mongodb::bson::DateTime::now().timestamp_millis() + 60_000;
    let result = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": deleting.id.as_str(), "op_lease.op_id": &lease.op_id},
            doc! {"$set": {
                "op_lease.owner_member": "other-fixture-member",
                "op_lease.lease_until_ms": other_lease_until,
            }},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let incumbent = fixture.lease(&deleting.id).await;
    let candidate = fixture.candidate(&deleting.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    assert_eq!(fixture.harness.stored(&deleting.id).await, deleting);
    assert_eq!(fixture.lease(&deleting.id).await, incumbent);
    let harness = &fixture.harness;
    let runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(runtime
        .homes
        .contains_key(&AgentSlot::new(deleting.id.as_str())));
    assert_eq!(runtime.worktrees.len(), 1);
    fixture.database.drop().await.unwrap();
}

mod durable_control_tests;

pub(super) async fn exercise_c5_stop_first_prompt_restart_without_conflict() {
    use crate::sandbox::agent_process_proof::RestartObservation;
    use layer2_core::sandbox::{AgentRestartControl, AgentRestartService};
    use layer2_core::{Authorization, Caller, Capability};

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let admitted = fixture.admit_with_funded_prompt("stop-first-prompt").await;
    let candidate = fixture.candidate(&admitted.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let native_id = ready.conversation.conversation_id.as_deref().unwrap();
    let commands = fixture.database.collection::<Document>("agent_commands");
    let command_filter = doc! {"agent_id": ready.id.as_str()};
    let first = commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        first.get_str("status"),
        Ok("pending_startup" | "queued" | "running")
    ));
    harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let stop = fixture.lease(&ready.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&ready.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    let ack = harness
        .store
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ack.conversation_id, native_id);
    assert_eq!(ack.stop.operation_id, stop.op_id);
    assert!(harness
        .backend
        .snapshot(&harness.runtime)
        .await
        .unwrap()
        .agents
        .is_empty());
    let settled = commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.get("_id"), first.get("_id"));
    assert_eq!(settled.get_str("status").ok(), Some("interrupted"));
    assert_eq!(
        settled
            .get_document("interruption")
            .unwrap()
            .get_str("op_id")
            .ok(),
        Some(stop.op_id.as_str())
    );

    let caller = Caller {
        subject: ready.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let service = AgentRestartService::new(
        harness.store.clone(),
        Arc::new(RestartObservation {
            store: harness.store.clone(),
        }),
    );
    let accepted = service
        .restart(&caller, &ready.id, "restart-first-prompt")
        .await
        .unwrap();
    let row = fixture.row(&ready.id).await;
    let predecessor = row.get_document("control_restart_predecessor_v1").unwrap();
    let stop_evidence = predecessor.get_document("stop_evidence").unwrap();
    let stored_stop = mongodb::bson::deserialize_from_document::<
        layer2_core::sandbox::store::AgentStopReceipt,
    >(stop_evidence.clone())
    .unwrap();
    assert_eq!(stored_stop, ack.stop);
    assert_eq!(predecessor.get_str("conversation_id").unwrap(), native_id);
    let restarting = harness.stored(&ready.id).await;
    let lease = fixture.lease(&ready.id).await;
    let receiver_requests = harness.backend.requests().await.len();
    assert_eq!(restarting.status, AgentStatus::Restarting);
    assert_eq!(
        service
            .restart(&caller, &ready.id, "restart-first-prompt")
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(fixture.lease(&ready.id).await, lease);
    assert_eq!(harness.stored(&ready.id).await, restarting);
    assert_eq!(harness.backend.requests().await.len(), receiver_requests);
    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": ready.id.as_str(), "op_lease.op_id": &lease.op_id};
    assert_eq!(
        agents
            .update_one(
                filter.clone(),
                doc! {"$unset": {"control_restart_predecessor_v1": ""}},
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    assert!(matches!(
        harness
            .store
            .scoped_restart_source(&restarting, &lease)
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        agents
            .update_one(
                filter,
                doc! {"$set": {"control_restart_predecessor_v1": predecessor}},
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let restarted = harness.stored(&ready.id).await;
    assert_eq!(restarted.status, AgentStatus::Ready);
    assert_eq!(
        restarted.conversation.conversation_id.as_deref(),
        Some(native_id)
    );
    assert_eq!(
        restarted.conversation.runtime_generation,
        Some(accepted.next_incarnation)
    );
    assert_eq!(
        service
            .restart(&caller, &ready.id, "restart-first-prompt")
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    assert_eq!(harness.stored(&ready.id).await, restarted);
    assert_eq!(
        commands
            .count_documents(command_filter.clone())
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        commands.find_one(command_filter).await.unwrap(),
        Some(settled)
    );
    fixture.database.drop().await.unwrap();
}
