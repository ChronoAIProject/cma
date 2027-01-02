use super::*;

use super::cleanup_scheduling_tests::ScopedDeleteFixture;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStoreError;

pub(super) struct RetainedConnectionFixture {
    pub(super) scope: ScopedDeleteFixture,
    worker: Arc<AgentWorker>,
}

impl RetainedConnectionFixture {
    pub(super) async fn new() -> Self {
        Self::from_scope(ScopedDeleteFixture::new().await)
    }

    pub(super) fn from_scope(scope: ScopedDeleteFixture) -> Self {
        Self::with_managed_documents(scope, false)
    }

    pub(super) fn with_managed_documents(
        scope: ScopedDeleteFixture,
        managed_documents: bool,
    ) -> Self {
        let harness = &scope.harness;
        harness
            .registry
            .install_ownership(scope.coordinator.clone());
        let worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: harness.store.clone(),
                adapter: harness.adapter.clone(),
                skills: Arc::new(EmptyAgentSkillResolver),
                registry: harness.registry.clone(),
                updates: harness.updates.clone(),
                operations: AgentOperationService::new(
                    harness.store.clone(),
                    harness.registry.clone(),
                ),
            },
            AgentWorkerConfig::new("fixture-member", DEPLOYMENT_ID)
                .with_ownership(Some(scope.coordinator.clone()))
                .with_managed_documents(managed_documents),
        );
        Self { scope, worker }
    }

    pub(super) async fn ready(&self, key: &str) -> Agent {
        let agent = self.scope.harness.admit(key, Vec::new()).await;
        let candidate = self.scope.candidate(&agent.id).await;
        self.scope.run(&candidate).await;
        let ready = self.scope.harness.stored(&agent.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        ready
    }

    // A restarted manager needs to recover the persisted runtime attachment
    // without a live local route.
    pub(super) async fn ready_without_local_route(&self, key: &str) -> Agent {
        let ready = self.ready(key).await;
        let target = Harness::target(&ready);
        let harness = &self.scope.harness;
        assert!(harness.registry.target_is_attached(&target));
        let owner = self.scope.coordinator.local(&ready.id).await.unwrap();
        harness.registry.detach_owner(&owner.token);
        assert!(harness.registry.resolve(&target).is_none());
        ready
    }

    pub(super) async fn settled_fence(&self, id: &AgentId) -> u64 {
        settled_agent_fence(&self.scope, id).await
    }

    pub(super) async fn reconcile(&self) -> Result<usize, SandboxStoreError> {
        let routing = DispatchRouting::fixture();
        let view = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let connections = self
            .worker
            .scoped_connections(self.scope.harness.store.clone());
        connections
            .reconcile_in(&view.work_scope().unwrap(), SystemTime::now())
            .await
    }
}

pub(super) async fn settled_agent_fence(scope: &ScopedDeleteFixture, id: &AgentId) -> u64 {
    let row = scope.row(id).await;
    let retained = row.get_document("op_lease").unwrap();
    assert!(
        !retained.contains_key("op_id"),
        "a completed startup has no active lease"
    );
    u64::try_from(retained.get_i64("op_fence").unwrap()).unwrap()
}

#[tokio::test]
async fn exact_stream_eof_removes_the_route_and_reports_complete_ownership() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let probe = Arc::new(ConnectionLossProbe::default());
    assert!(registry.install_connection_loss_handler(probe.clone()));
    let id = AgentId::generate();
    let (input, updates, sender) = channels();
    let attachment = registry
        .attach(
            id.clone(),
            "conversation-eof".into(),
            3,
            9,
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            input,
            updates,
            Arc::new(NoopRecorder),
        )
        .unwrap();
    registry.publish_and_activate(&attachment).unwrap();
    let identity = attachment.identity();

    drop(sender);
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if !probe.seen.lock().unwrap().is_empty() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("EOF callback completed");

    assert_eq!(*probe.seen.lock().unwrap(), vec![identity]);
    let (stale_input, stale_updates, _stale_sender) = channels();
    assert_eq!(
        registry
            .attach(
                id.clone(),
                "conversation-eof".into(),
                3,
                9,
                RuntimeCapabilities::default(),
                stale_input,
                stale_updates,
                Arc::new(NoopRecorder),
            )
            .unwrap_err(),
        LiveAgentRegistryError::StaleGeneration
    );
    assert!(registry
        .resolve(&LiveAgentTarget {
            agent_id: id,
            conversation_id: "conversation-eof".into(),
            runtime_generation: 3,
        })
        .is_none());
}

#[tokio::test]
async fn stale_eof_cannot_remove_or_recover_a_replacement_route() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let probe = Arc::new(ConnectionLossProbe::default());
    assert!(registry.install_connection_loss_handler(probe.clone()));
    let id = AgentId::generate();
    let (old_input, old_updates, old_sender) = channels();
    let old = registry
        .attach(
            id.clone(),
            "conversation-stable".into(),
            4,
            20,
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            old_input,
            old_updates,
            Arc::new(NoopRecorder),
        )
        .unwrap();
    registry.publish_and_activate(&old).unwrap();
    let stale_identity = old.identity();
    let (new_input, new_updates, _new_sender) = channels();
    let replacement = registry
        .attach(
            id.clone(),
            "conversation-stable".into(),
            4,
            21,
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            new_input,
            new_updates,
            Arc::new(NoopRecorder),
        )
        .unwrap();

    drop(old_sender);
    let target = LiveAgentTarget {
        agent_id: id.clone(),
        conversation_id: "conversation-stable".into(),
        runtime_generation: 4,
    };
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if registry.resolve(&target).is_none() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("stale route observed EOF");
    assert!(probe.seen.lock().unwrap().is_empty());
    registry.publish_and_activate(&replacement).unwrap();
    registry.connection_ended(stale_identity).await;

    assert!(probe.seen.lock().unwrap().is_empty());
    assert!(registry
        .resolve(&LiveAgentTarget {
            agent_id: id,
            ..target
        })
        .is_some());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn durable_eof_schedules_and_republishes_the_same_conversation() {
    let fixture = RetainedConnectionFixture::new().await;
    let harness = &fixture.scope.harness;
    let ready = fixture.ready("eof-recovery").await;
    let target = Harness::target(&ready);
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    let attachment = harness.registry.published_attachment(&target).unwrap();
    let lost = attachment.identity();
    let original = fixture.settled_fence(&ready.id).await;
    harness.registry.connection_ended(lost.clone()).await;
    assert!(harness.registry.resolve(&target).is_none());
    assert_eq!(harness.stored(&ready.id).await, ready);

    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    let recovered = harness.stored(&ready.id).await;
    assert_eq!(recovered.conversation, ready.conversation);
    assert_eq!(fixture.settled_fence(&ready.id).await, original);
    assert!(harness.registry.resolve(&target).is_some());
    assert_eq!(fixture.reconcile().await.unwrap(), 0);

    let replacement = harness.registry.published_attachment(&target).unwrap();
    let replacement = replacement.identity();
    assert_eq!(replacement.authority_fence, lost.authority_fence);
    assert_eq!(replacement.runtime_generation, lost.runtime_generation);
    assert_eq!(replacement.conversation_id, lost.conversation_id);
    assert_ne!(replacement.nonce, lost.nonce);
    harness.registry.connection_ended(lost).await;
    assert_eq!(
        harness
            .registry
            .published_attachment(&target)
            .unwrap()
            .identity(),
        replacement
    );

    let authority = fixture
        .scope
        .coordinator
        .acquire_target(&layer2_core::agent_ownership::AgentPlacementTarget {
            agent_id: ready.id.clone(),
            sandbox_id: ready.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    authority
        .run(async {
            let runtime_target = AgentRuntimeTarget {
                agent_id: target.agent_id.clone(),
                conversation_id: target.conversation_id.clone(),
                runtime_generation: target.runtime_generation,
            };
            harness
                .registry
                .request_reconnect(&runtime_target)
                .await
                .unwrap();
            assert!(harness.registry.resolve(&target).is_none());

            // The target-only reconnect invalidates the same authority even
            // when the persisted attachment still agrees with the receiver.
            let witness = harness
                .store
                .read_runtime_attachment(&authority.token, None)
                .await
                .unwrap()
                .expect("the verified attachment survives an in-memory reconnect request");
            assert_eq!(
                witness.attachment.authority_fence,
                replacement.authority_fence
            );
            let (input, updates, _sender) = channels();
            assert_eq!(
                harness
                    .registry
                    .attach_verified_runtime(
                        &witness,
                        input,
                        updates,
                        Arc::new(NoopRecorder),
                        false
                    )
                    .unwrap_err(),
                LiveAgentRegistryError::StaleGeneration
            );
            assert!(harness.registry.resolve(&target).is_none());
        })
        .await
        .unwrap();
    assert_eq!(harness.stored(&ready.id).await, recovered);
    assert_eq!(fixture.settled_fence(&ready.id).await, original);
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restart_reconciles_ready_working_and_waiting_approval_agents() {
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        let fixture = RetainedConnectionFixture::new().await;
        let harness = &fixture.scope.harness;
        let mut agent = fixture.ready_without_local_route(status.as_str()).await;
        let target = Harness::target(&agent);
        assert!(harness.registry.resolve(&target).is_none());
        let original = fixture.settled_fence(&agent.id).await;
        if status != AgentStatus::Ready {
            let expected = agent.revision;
            agent.status = status;
            agent.conversation.active_turn = Some(41);
            agent.revision += 1;
            harness
                .store
                .save_agent(expected, agent.clone())
                .await
                .unwrap();
        }

        assert_eq!(fixture.reconcile().await.unwrap(), 1);
        let recovered = harness.stored(&agent.id).await;
        assert_eq!(recovered.status, status);
        assert_eq!(
            recovered.conversation.active_turn,
            agent.conversation.active_turn
        );
        assert_eq!(
            recovered.conversation.conversation_id,
            agent.conversation.conversation_id
        );
        assert_eq!(fixture.settled_fence(&agent.id).await, original);
        assert!(harness.registry.resolve(&target).is_some());
        fixture.scope.database.drop().await.unwrap();
    }
}

pub(super) async fn c3e_parked_observation_cannot_publish_over_successor() {
    use crate::store::agent_log_segments::startup_failure::tests::configure_funding;
    use layer2_core::agent_ownership::AgentPlacementTarget;
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{AgentDeleteRequest, AgentWorkerStore};
    use layer3_adapter::owner_protocol::{OwnershipFailure, OwnershipPhase};
    use mongodb::bson::{doc, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let fixture = ScopedDeleteFixture::with_client(client.clone(), None).await;
    let harness = &fixture.harness;
    configure_funding(&fixture.database, &harness.workspace.owner).await;
    let agent = harness
        .admit_with_first_message("park-preempted", Vec::new(), Some("Run only if current"))
        .await;
    let candidate = fixture.candidate(&agent.id).await;
    let placement = AgentPlacementTarget {
        agent_id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
    };
    let authority = fixture
        .coordinator
        .acquire_target(&placement)
        .await
        .unwrap()
        .unwrap();
    let store = MongoSandboxStore::open(&client, fixture.database.name())
        .await
        .unwrap()
        .enable_agent_ownership(authority.token.instance_id.clone())
        .await
        .unwrap()
        .with_agent_inspection_parking(true);
    let routing = DispatchRouting::fixture();
    let view = routing.snapshot(tokio::time::Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let claimed = authority
        .run(store.claim_in(&scope, &candidate, SystemTime::now(), None))
        .await
        .unwrap()
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    assert_eq!(claimed.lease.op_kind, MajorOpKind::StartAgent);
    let command = &claimed.first_command.as_ref().unwrap().envelope.command_id;
    let command_rows = fixture.database.collection::<Document>("agent_commands");
    let command_filter = doc! {"_id": command.as_str()};
    let original_command = command_rows
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let binding = claimed.sandbox.runtime.as_ref().unwrap();
    let refusal = OwnershipFailure::http(OwnershipPhase::Challenge, 403);
    assert!(store
        .park_agent_inspection(
            &authority.token,
            &claimed.agent,
            &claimed.lease,
            binding,
            refusal
        )
        .await
        .unwrap());
    assert!(store.agent_inspection_parked(&agent.id).await.unwrap());

    let parked = store.get_agent(&agent.id).await.unwrap().unwrap();
    store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&parked),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let successor = fixture.row(&agent.id).await;
    let delete = fixture.lease(&agent.id).await;
    assert_eq!(delete.op_kind, MajorOpKind::DeleteAgent);
    assert!(delete.op_fence > claimed.lease.op_fence);

    assert!(authority
        .run(store.confirm_agent_inspection(&claimed.agent, &claimed.lease, binding))
        .await
        .map_or(true, |result| result.is_err()));
    assert!(!store
        .park_agent_inspection(
            &authority.token,
            &claimed.agent,
            &claimed.lease,
            binding,
            refusal
        )
        .await
        .unwrap());
    assert_eq!(fixture.row(&agent.id).await, successor);
    let command = command_rows
        .find_one(command_filter)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.get("_id"), original_command.get("_id"));
    assert!(harness.backend.prompt_acceptances().is_empty());
    fixture.database.drop().await.unwrap();
}
