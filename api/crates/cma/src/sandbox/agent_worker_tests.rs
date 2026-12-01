use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
    SandboxProfileContent, SandboxProfileSnapshot, SkillRef, SkillSource, ThinkingEffort,
    WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
};
use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionResult, AgentAdmissionStore as _, AgentControlStore as _,
    AgentControlTarget, AgentConversationMutation, AgentConversationStore as _, AgentDeleteRequest,
    AgentLogStore as _, AgentStore as _, AgentWorkerStore as _, SandboxEventStore as _,
    SandboxStore as _, WorkspaceStore as _, WorktreeStore as _,
};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentOperationService, AgentOrigin, AgentRuntimeError,
    AgentRuntimeRegistry, AgentRuntimeTarget, AgentStatus, AgentStopReason, AgentWorkStep,
    DurableAgentUpdateRecorder, FirstMessageDelivery, FirstMessageRecord, InMemorySandboxStore,
    ResolvedAgentSkill, RuntimeBinding, Sandbox, SandboxCredentialAuthority,
    SandboxCredentialState, SandboxLimits, SandboxOrigin, SandboxSignInState, SandboxStatus,
    SandboxWorkState, SandboxWorkStep, Workspace, WorkspaceOrigin, WorkspaceSource,
    WorkspaceStatus, WorkspaceWorkState, WorkspaceWorkStep, WorktreeStatus,
};
use layer2_core::{
    rfc3339_at, AgentId, AgentProfileId, RuntimeCapabilities, RuntimeCapability, SandboxId,
    SandboxProfileId, ServiceId, SkillId, SubjectId, WorkspaceId, WorkspaceProfileId, WorktreeId,
};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::hosted::InMemoryHostedBackend;
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, CommandPlan, CredentialPlan,
    MutationProvenance, RuntimeIdentity, WorkspacePlan,
};
use layer3_adapter::wire::WireOperation;
use layer3_adapter::{
    AdapterError, AgentSkill, AgentSlot, ConversationInput, ConversationInputSender,
    ConversationUpdate, RuntimeCredential, RuntimeHandle, SandboxAdapter, SandboxCapacity,
    SandboxSpec, WorkspaceSource as AdapterWorkspaceSource,
};
use tokio::sync::mpsc;

use super::agent_skills::{AgentSkillResolutionError, AgentSkillResolver, EmptyAgentSkillResolver};
use super::agent_worker::{AgentWorker, AgentWorkerConfig, AgentWorkerDependencies};
use super::live_agents::{
    LiveAgentAttachmentIdentity, LiveAgentConnectionLossHandler, LiveAgentRegistry,
    LiveAgentRegistryError, LiveAgentTarget,
};

mod lifecycle_mongo {
    use super::*;
    use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
    use crate::sandbox::agent_worker::support::effects::{
        AgentOperationClaim, AgentPurgePlan, ScopedAgentConnections, ScopedAgentControls,
        ScopedAgentOperations,
    };
    use crate::sandbox::agent_worker::support::lifecycle_failure::{
        AgentStartupWriteCustody, AgentStartupWrites, StartupTiming,
    };
    use crate::sandbox::agent_worker::{ConnectionSweep, ScheduleOutcome};
    use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, ExecError, OperationContext, Outcome, QuiescenceProof, RollbackCause,
    };
    use crate::store::agent_ownership::MongoAgentOwnership;
    use crate::store::MongoSandboxStore;
    use cma_am_mongo_primitives::guarded::{
        preempt_with_fence, transition_with_fence_where, PreemptionOutcome, TransitionOutcome,
    };
    use layer2_core::agent_ownership::{
        AgentPlacementTarget, ConfirmedMembership, Member, Membership, MembershipUpdate,
        OwnershipCoordinator, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
    };
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
    use layer3_adapter::wire::v4::{StopAgentPayload, StopAgentRequest};
    use mongodb::bson::{doc, Document};
    use std::collections::BTreeSet;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_failed_startup_settles_exact_custody_atomically() {
        exercise_failed_startup(false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
    async fn c3_failed_startup_replays_only_after_confirmed_readback() {
        exercise_failed_startup(true).await;
    }

    async fn exercise_failed_startup(lose_ack: bool) {
        use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
        use crate::store::agent_log_segments::startup_failure::{
            tests::{assert_publication, configure_funding},
            MongoAgentStartupCustody,
        };
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use layer2_core::sandbox::lifecycle::OpExecPhase;
        use layer3_adapter::wire::v4::{
            AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, PurgeAgentSlotPayload,
            PurgeAgentSlotRequest, WorktreeTarget,
        };

        let uri = if lose_ack {
            std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
                .expect("C3 MongoDB failpoint fixture is required")
        } else {
            std::env::var("CHRONO_TEST_MONGODB_URI")
                .expect("C3 MongoDB replica set fixture is required")
        };
        let fixture = StartupFixture::with_client(
            Arc::new(EmptyAgentSkillResolver),
            8,
            &uri,
            None,
            false,
            false,
        )
        .await;
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database = fixture.database.name();
        configure_funding(&fixture.database, &fixture.harness.workspace.owner).await;
        let agent = fixture
            .harness
            .admit_with_first_message(
                "rollback-original",
                Vec::new(),
                Some("original startup prompt"),
            )
            .await;
        let app = format!("c3-w18-{}", uuid::Uuid::new_v4().simple());
        let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let transactions = Arc::new(AtomicUsize::new(0));
        let traced = transactions.clone();
        options.command_event_handler =
            Some(mongodb::event::EventHandler::callback(move |event| {
                if matches!(event, mongodb::event::command::CommandEvent::Started(event)
                if event.command.get_bool("startTransaction").ok() == Some(true))
                {
                    traced.fetch_add(1, Ordering::Relaxed);
                }
            }));
        let writer_client = mongodb::Client::with_options(options).unwrap();
        let store = Arc::new(
            MongoSandboxStore::open(&writer_client, database)
                .await
                .unwrap()
                .enable_agent_ownership(MEMBER.into())
                .await
                .unwrap(),
        );
        let custody = MongoAgentStartupCustody::new(store.clone());
        let authority = fixture
            .coordinator
            .acquire(&agent.id)
            .await
            .unwrap()
            .unwrap();
        let shard = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
        let candidate = ScopedCandidate {
            id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            shard_id: shard,
            placement_revision: 1,
        };
        let scope = WorkScope {
            member_instance_id: MEMBER,
            protocol: PROTOCOL_VERSION,
            buckets: &[shard],
            placement_revision: 1,
        };
        let admin = client.database("admin");

        authority
            .run(async {
                let mut claim = store
                    .claim_in(&scope, &candidate, SystemTime::now(), None)
                    .await
                    .map_err(|error| error.store_error)
                    .unwrap()
                    .unwrap();
                assert!(claim.first_command.is_some());
                assert!(claim.first_command_hold.is_some());
                let agents = fixture.database.collection::<Document>("agents");
                let cause = RollbackCause::EffectRefused;
                let state = fixture
                    .harness
                    .adapter
                    .runtime_status(&fixture.harness.runtime)
                    .await
                    .unwrap();
                let workspace = WorktreeTarget {
                    workspace: claim.workspace.name.clone(),
                    name: claim.worktree.name.clone(),
                };
                let payload = OpenAgentCompletePayload {
                    rt_op_id: claim
                        .lease
                        .effect_keys(agent.id.as_str())
                        .supervisor_operation_key("open_agent_complete")
                        .to_string(),
                    resources: AgentResourcePlan {
                        agent_id: AgentSlot::new(agent.id.as_str()),
                        worktree: workspace.clone(),
                        base: claim.workspace.resolved_commit.clone().unwrap(),
                        files: Vec::new(),
                        symlinks: Vec::new(),
                        skills: Vec::new(),
                    },
                    launch: AgentProcessPlan {
                        program: "fixture".into(),
                        args: Vec::new(),
                        env: BTreeMap::new(),
                    },
                };
                let provenance = MutationProvenance {
                    originating_fence: claim.lease.originating_fence(),
                    runtime: RuntimeIdentity {
                        sandbox_id: state.sandbox_id,
                        generation: state.generation,
                        home_identity: state.home_identity,
                        boot_id: state.boot_id.clone(),
                    },
                    workspace_id: Some(claim.workspace.id.to_string()),
                };
                let payload = mongodb::bson::serialize_to_document(&payload).unwrap();
                let provenance = mongodb::bson::serialize_to_document(&provenance).unwrap();
                let mut fields = doc! {"op_lease.phase": "fencing_rollback",
                "op_rollback_cause": mongodb::bson::serialize_to_bson(&cause).unwrap()};
                if !lose_ack {
                    fields.insert("startup_open_payload", &payload);
                    fields.insert("startup_open_provenance", &provenance);
                }
                let mut session = client.start_session().await.unwrap();
                crate::store::start_transaction(&mut session).await.unwrap();
                assert_eq!(
                    transition_with_fence_where(
                        &agents,
                        &mut session,
                        claim.agent.id.as_str(),
                        claim.lease.op_fence,
                        "starting",
                        doc! {"op_lease.phase": "executing"},
                        doc! {"$set": fields},
                    )
                    .await
                    .unwrap(),
                    TransitionOutcome::Applied
                );
                session.commit_guarded().await.unwrap();
                claim.lease.phase = OpExecPhase::FencingRollback;
                let mut context = OperationContext {
                    sandbox_id: agent.sandbox_id.clone(),
                    resource: OperationResource::Agent(agent.id.to_string()),
                    lease: claim.lease.clone(),
                    owner_epoch: claim.receiver_epoch.unwrap(),
                    runtime_generation: state.generation,
                    attempt: 0,
                    quiescence_target: QuiescenceTarget::AgentSlot {
                        runtime_id: fixture.harness.runtime.0.clone(),
                        boot_id: state.boot_id.clone(),
                        slot: agent.id.to_string(),
                        authority_fence: claim.lease.op_fence,
                    },
                };
                let current = || authority.is_current();
                if !lose_ack {
                    let filter = doc! {"_id": agent.id.as_str()};
                    let mismatches: [(&str, mongodb::bson::Bson, mongodb::bson::Bson); 6] = [
                        (
                            "startup_open_provenance.runtime.boot_id",
                            "different-boot".into(),
                            provenance.get_document("runtime").unwrap()["boot_id"].clone(),
                        ),
                        (
                            "startup_open_provenance.runtime.generation",
                            99_i64.into(),
                            provenance.get_document("runtime").unwrap()["generation"].clone(),
                        ),
                        (
                            "startup_open_provenance.runtime.home_identity",
                            "different-home".into(),
                            provenance.get_document("runtime").unwrap()["home_identity"].clone(),
                        ),
                        (
                            "startup_open_provenance.workspace_id",
                            "different-workspace".into(),
                            provenance["workspace_id"].clone(),
                        ),
                        (
                            "startup_open_provenance.originating_fence",
                            99_i64.into(),
                            provenance["originating_fence"].clone(),
                        ),
                        (
                            "startup_open_payload.resources.agent_id",
                            "different-slot".into(),
                            payload.get_document("resources").unwrap()["agent_id"].clone(),
                        ),
                    ];
                    for (path, wrong, original) in mismatches {
                        agents
                            .update_one(filter.clone(), doc! {"$set": {(path): wrong}})
                            .await
                            .unwrap();
                        assert!(
                            matches!(
                                custody
                                    .reserve_startup_purge(&claim, &context, &current)
                                    .await,
                                Err(SandboxStoreError::Corrupt(_))
                            ),
                            "{path}"
                        );
                        let row = agents.find_one(filter.clone()).await.unwrap().unwrap();
                        assert_eq!(row.get_str("status").unwrap(), "starting");
                        assert!(!row.contains_key("startup_purge_reservation"));
                        agents
                            .update_one(filter.clone(), doc! {"$set": {(path): original}})
                            .await
                            .unwrap();
                    }
                    agents
                        .update_one(
                            filter.clone(),
                            doc! {"$unset": {"startup_open_provenance": ""}},
                        )
                        .await
                        .unwrap();
                    assert!(matches!(
                        custody
                            .reserve_startup_purge(&claim, &context, &current)
                            .await,
                        Err(SandboxStoreError::Corrupt(_))
                    ));
                    agents
                        .update_one(
                            filter,
                            doc! {"$set": {"startup_open_provenance": &provenance}},
                        )
                        .await
                        .unwrap();
                }
                let mut reserved = custody
                    .reserve_startup_purge(&claim, &context, &current)
                    .await
                    .unwrap()
                    .unwrap();
                if !lose_ack {
                    let prior_fence = reserved.authority_fence;
                    let pinned_origin = reserved.provenance.clone();
                    let incumbent = claim.lease.clone();
                    let successor = incumbent.reacquire_expired(incumbent.lease_until_ms).unwrap();
                    let mut session = client.start_session().await.unwrap();
                    crate::store::start_transaction(&mut session).await.unwrap();
                    assert_eq!(preempt_with_fence(
                        &agents, &mut session, agent.id.as_str(),
                        mongodb::bson::serialize_to_document(&successor).unwrap(), Document::new(),
                    ).await.unwrap(), PreemptionOutcome::Applied { fence: successor.op_fence });
                    session.commit_guarded().await.unwrap();
                    claim.lease = successor.clone();
                    context.lease = successor;
                    let QuiescenceTarget::AgentSlot { authority_fence, .. } = &mut context.quiescence_target else { unreachable!() };
                    *authority_fence = context.lease.op_fence;
                    reserved = custody.reserve_startup_purge(&claim, &context, &current).await.unwrap().unwrap();
                    assert!(reserved.authority_fence > prior_fence);
                    assert_eq!(reserved.provenance, pinned_origin);
                }
                let request = PurgeAgentSlotRequest::new_v4(
                    reserved.authority_fence,
                    PurgeAgentSlotPayload {
                        rt_op_id: context.quiescence_key().to_string(),
                        slot: AgentSlot::new(agent.id.as_str()),
                        worktree: Some(workspace),
                    },
                    reserved.provenance,
                );
                let receipt = fixture
                    .harness
                    .adapter
                    .purge_agent_slot(&fixture.harness.runtime, &request)
                    .await
                    .unwrap();
                let proof = AgentOperationClaim::verify_purge_reply(
                    &context,
                    reserved.authority_fence,
                    receipt,
                )
                .unwrap();

                if lose_ack {
                    admin.run_command(doc! {
                    "configureFailPoint": "failCommand", "mode": "alwaysOn",
                    "data": {
                        "failCommands": ["commitTransaction"], "appName": &app,
                        "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                            "errmsg": "injected startup failure commit acknowledgement loss"},
                    },
                }).await.unwrap();
                    let before = transactions.load(Ordering::Relaxed);
                    let ambiguous = custody
                        .publish_failed_startup(&claim, &context, &proof, cause, &current)
                        .await;
                    admin
                        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
                        .await
                        .unwrap();
                    assert!(
                        matches!(ambiguous, Err(SandboxStoreError::Unavailable(_))),
                        "{ambiguous:?}"
                    );
                    assert_eq!(transactions.load(Ordering::Relaxed) - before, 2);
                    assert_publication(&client, database, &claim, true).await;
                } else {
                    let id = doc! {"_id": agent.id.as_str()};
                    agents.update_one(id.clone(), doc! {"$set": {"startup_open_provenance.runtime.boot_id": "different-after-purge"}}).await.unwrap();
                    assert!(matches!(custody.publish_failed_startup(&claim, &context, &proof, cause, &current).await, Err(SandboxStoreError::Corrupt(_))));
                    assert_publication(&client, database, &claim, false).await;
                    agents.update_one(id, doc! {"$set": {"startup_open_provenance": &provenance}}).await.unwrap();
                    let mut wrong_hold = claim.clone();
                    wrong_hold.first_command_hold = Some("different-claim".into());
                    assert_eq!(
                        custody
                            .publish_failed_startup(&wrong_hold, &context, &proof, cause, &current)
                            .await,
                        Err(SandboxStoreError::Conflict)
                    );
                    assert_publication(&client, database, &claim, false).await;
                    assert_eq!(
                        custody
                            .publish_failed_startup(&claim, &context, &proof, cause, &current)
                            .await
                            .unwrap(),
                        Confirmed::Applied(())
                    );
                }
                assert_eq!(
                    custody
                        .publish_failed_startup(&claim, &context, &proof, cause, &current)
                        .await
                        .unwrap(),
                    Confirmed::Replayed(())
                );
                assert_publication(&client, database, &claim, true).await;
            })
            .await
            .unwrap();
        fixture.database.drop().await.unwrap();
    }

    #[derive(Default)]
    struct StartupEffects {
        ready: Mutex<Vec<AgentStartupReady>>,
        controls: Mutex<Vec<(AgentId, SandboxId)>>,
    }

    #[async_trait::async_trait]
    impl ScopedAgentControls for StartupEffects {
        async fn due_control_in(
            &self,
            scope: &WorkScope<'_>,
            _: SystemTime,
            limit: u16,
            _: &BTreeSet<AgentId>,
        ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
            Ok(self
                .controls
                .lock()
                .unwrap()
                .iter()
                .map(|(id, sandbox_id)| ScopedCandidate {
                    id: id.clone(),
                    sandbox_id: sandbox_id.clone(),
                    shard_id: layer2_core::sandbox_shard_id(sandbox_id.as_str()),
                    placement_revision: scope.placement_revision,
                })
                .filter(|candidate| scope.accepts(candidate))
                .take(usize::from(limit))
                .collect())
        }

        async fn claim_control_in(
            &self,
            _: &WorkScope<'_>,
            _: &ScopedCandidate<AgentId>,
            _: SystemTime,
            _: Option<u64>,
        ) -> Result<Option<AgentOperationClaim>, SandboxStoreError> {
            Ok(None)
        }

        async fn confirm_claim(
            &self,
            _: &AgentOperationClaim,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("the scenario has no control claim")
        }

        async fn run_control(&self, _: &AgentOperationClaim) -> Result<Outcome, ExecError> {
            panic!("the scenario has no control operation")
        }
    }

    #[async_trait::async_trait]
    impl ScopedAgentConnections for StartupEffects {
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
            receipt: &AgentStartupReady,
        ) -> Result<(), SandboxStoreError> {
            self.ready.lock().unwrap().push(receipt.clone());
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl AgentStartupWriteCustody for StartupEffects {
        async fn reserve_startup_purge(
            &self,
            _: &AgentStartupClaim,
            _: &OperationContext,
            _: &(dyn Fn() -> bool + Sync),
        ) -> Result<Option<AgentPurgePlan>, SandboxStoreError> {
            panic!("reply loss must neither initiate rollback nor purge the opened slot")
        }

        async fn schedule_startup_hold(
            &self,
            _: &AgentStartupClaim,
            _: &OperationContext,
            _: i64,
            _: &(dyn Fn() -> bool + Sync),
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("the Open replay fixture must complete without a runtime hold")
        }

        async fn publish_failed_startup(
            &self,
            _: &AgentStartupClaim,
            _: &OperationContext,
            _: &QuiescenceProof,
            _: RollbackCause,
            _: &(dyn Fn() -> bool + Sync),
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("the scenario must never publish Failed")
        }
    }

    struct StartupFixture {
        database: mongodb::Database,
        coordinator: Arc<OwnershipCoordinator>,
        harness: Harness<MongoSandboxStore>,
        worker: Arc<AgentWorker>,
        effects: Arc<StartupEffects>,
    }

    impl StartupFixture {
        async fn new(skills: Arc<dyn AgentSkillResolver>) -> Self {
            Self::with_capacity(skills, 8).await
        }

        async fn with_capacity(skills: Arc<dyn AgentSkillResolver>, max_owned_agents: u32) -> Self {
            let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
                .expect("C3 MongoDB replica set fixture is required");
            Self::with_client(skills, max_owned_agents, &uri, None, false, false).await
        }

        async fn with_live_connections(uri: &str) -> Self {
            Self::with_client(Arc::new(EmptyAgentSkillResolver), 8, uri, None, false, true).await
        }

        async fn with_client(
            skills: Arc<dyn AgentSkillResolver>,
            max_owned_agents: u32,
            uri: &str,
            pin_client: Option<mongodb::Client>,
            production_controls: bool,
            production_connections: bool,
        ) -> Self {
            let client = mongodb::Client::with_uri_str(uri).await.unwrap();
            let name = format!("c3_open_{}", uuid::Uuid::new_v4().simple());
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
                    max_owned_agents,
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
            let mut harness =
                Harness::with_store_services_home(store.clone(), skills.clone(), 2, None, true)
                    .await;
            harness.now = SystemTime::now();
            let (pin_client, pin_ownership) = match pin_client {
                Some(pin_client) => {
                    let ownership =
                        Arc::new(MongoAgentOwnership::open(&pin_client, &name).await.unwrap());
                    (pin_client, ownership)
                }
                None => (client, ownership),
            };
            let agents = pin_client
                .database(database.name())
                .collection::<Document>("agents");
            let effects = Arc::new(StartupEffects::default());
            let worker = AgentWorker::new(
                AgentWorkerDependencies {
                    store: store.clone(),
                    adapter: harness.adapter.clone(),
                    skills,
                    registry: harness.registry.clone(),
                    updates: harness.updates.clone(),
                    operations: AgentOperationService::new(store.clone(), harness.registry.clone()),
                },
                AgentWorkerConfig::new(MEMBER, DEPLOYMENT_ID)
                    .with_ownership(Some(coordinator.clone())),
            );
            let controls: Arc<dyn ScopedAgentControls> = if production_controls {
                worker.mongo_controls(store.clone())
            } else {
                effects.clone()
            };
            let connections: Arc<dyn ScopedAgentConnections> = if production_connections {
                worker.scoped_connections(store)
            } else {
                effects.clone()
            };
            worker
                .install_scoped_operations(
                    ScopedAgentOperations {
                        controls,
                        connections,
                    },
                    AgentStartupWrites::new(pin_client, agents, effects.clone(), pin_ownership),
                    layer3_adapter::codex::CodexConfig::default(),
                )
                .unwrap();
            harness.worker = worker.clone();
            Self {
                database,
                coordinator,
                harness,
                worker,
                effects,
            }
        }

        async fn authority(&self, agent: &Agent) -> Arc<layer2_core::agent_ownership::Authority> {
            self.coordinator
                .acquire_target(&AgentPlacementTarget {
                    agent_id: agent.id.clone(),
                    sandbox_id: agent.sandbox_id.clone(),
                })
                .await
                .unwrap()
                .unwrap()
        }

        async fn reconcile_connections(&self, routing: &DispatchRouting) -> usize {
            let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
            let scope = placement.work_scope().unwrap();
            self.worker
                .reconcile_connections_in(SystemTime::now(), &scope)
                .await
                .unwrap()
        }

        async fn admitted_lease(&self, agent_id: &AgentId) -> ActiveOpLease {
            let document = self
                .database
                .collection::<Document>("agents")
                .find_one(doc! {"_id": agent_id.as_str()})
                .await
                .unwrap()
                .unwrap();
            mongodb::bson::deserialize_from_document(
                document.get_document("op_lease").unwrap().clone(),
            )
            .unwrap()
        }
    }

    const MEMBER: &str = "fixture-member";

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn settings_survive_reattachment_with_original_profile_and_open_receipt() {
        super::settings_replay_tests::exercise().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_original_first_command_can_retry_after_released_claim() {
        use super::first_message_contention_tests::scoped_startup::Fixture;
        use crate::sandbox::agent_worker::ScheduleOutcome;
        use layer2_core::sandbox::agent_io::{
            AgentCommandWorkerStore, CommandClaimRequest, CommandLedgerError,
        };

        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("C3 MongoDB replica set fixture is required");
        let fixture = Fixture::new(mongodb::Client::with_uri_str(uri).await.unwrap()).await;
        let harness = &fixture.harness;
        let agent = harness
            .admit_with_first_message("handoff-first-command", Vec::new(), Some("original prompt"))
            .await;
        let admitted = fixture.command(&agent).await.unwrap();
        assert_eq!(admitted.get_str("status").unwrap(), "pending_startup");
        assert_eq!(
            fixture.run_startup(&agent.id).await,
            ScheduleOutcome::Completed
        );
        let ready = harness.stored(&agent.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        let authority = fixture.authority(&ready).await;
        let store = harness.store.as_ref();
        let claim = |holder: &str| {
            let now = SystemTime::now();
            CommandClaimRequest {
                agent_id: ready.id.clone(),
                holder: holder.into(),
                now: rfc3339_at(now),
                expires_at: rfc3339_at(now + Duration::from_secs(10)),
            }
        };
        authority
            .run(async {
                let first = store
                    .claim_next_command(claim("first-dispatch"))
                    .await
                    .unwrap()
                    .unwrap();
                let first = first.work.lease.unwrap().claim;
                assert_eq!(admitted.get_str("_id").unwrap(), first.command_id.as_str());

                store
                    .release_command_claim(&first, rfc3339_at(SystemTime::now()))
                    .await
                    .unwrap();
                let next = store
                    .claim_next_command(claim("retry-dispatch"))
                    .await
                    .unwrap()
                    .unwrap();
                assert!(next.work.dispatch.is_none());
                let next = next.work.lease.unwrap().claim;
                assert_eq!(next.command_id, first.command_id);
                assert!(next.fence > first.fence);
                assert!(matches!(
                    store
                        .release_command_claim(&first, rfc3339_at(SystemTime::now()))
                        .await,
                    Err(CommandLedgerError::StaleClaim | CommandLedgerError::Conflict)
                ));
                assert!(store
                    .claim_next_command(claim("contending-dispatch"))
                    .await
                    .unwrap()
                    .is_none());
            })
            .await
            .unwrap();
        fixture.database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_reconciliation_recovers_orphaned_recording_without_replacing_live_owner() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("C3 MongoDB replica set fixture is required");
        let fixture = StartupFixture::with_live_connections(&uri).await;
        let harness = &fixture.harness;
        let routing = DispatchRouting::fixture();
        let orphan = harness.admit("orphaned-recording", Vec::new()).await;
        assert_eq!(
            harness.run_scoped_startup(&routing, &orphan.id).await,
            Some(ScheduleOutcome::Completed)
        );
        let orphan = harness.stored(&orphan.id).await;
        let orphan_target = Harness::target(&orphan);
        assert!(harness.registry.resolve(&orphan_target).is_some());
        harness
            .registry
            .install_ownership(fixture.coordinator.clone());
        let authority = fixture.authority(&orphan).await;
        assert!(!harness
            .registry
            .owned_target_is_recording(&orphan_target, &authority.token));

        let healthy = harness.admit("healthy-recording", Vec::new()).await;
        assert_eq!(
            harness.run_scoped_startup(&routing, &healthy.id).await,
            Some(ScheduleOutcome::Completed)
        );
        let healthy = harness.stored(&healthy.id).await;
        let healthy_target = Harness::target(&healthy);
        let healthy_owner = fixture.authority(&healthy).await;
        assert!(harness
            .registry
            .owned_target_is_recording(&healthy_target, &healthy_owner.token));

        assert_eq!(fixture.reconcile_connections(&routing).await, 1);
        assert!(harness
            .registry
            .owned_target_is_recording(&orphan_target, &authority.token));
        assert!(harness
            .registry
            .owned_target_is_recording(&healthy_target, &healthy_owner.token));
        assert_eq!(fixture.reconcile_connections(&routing).await, 0);
        fixture.database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_reconciliation_recovers_later_agent_after_corrupt_attachment() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("C3 MongoDB replica set fixture is required");
        let fixture = StartupFixture::with_live_connections(&uri).await;
        let harness = &fixture.harness;
        let routing = DispatchRouting::fixture();
        harness
            .registry
            .install_ownership(fixture.coordinator.clone());
        let mut stored = Vec::new();
        for name in ["corrupt-first", "recover-second"] {
            let admitted = harness.admit(name, Vec::new()).await;
            assert_eq!(
                harness.run_scoped_startup(&routing, &admitted.id).await,
                Some(ScheduleOutcome::Completed)
            );
            let agent = harness.stored(&admitted.id).await;
            harness
                .registry
                .detach_owner(&fixture.authority(&agent).await.token);
            assert!(harness.registry.resolve(&Harness::target(&agent)).is_none());
            stored.push(agent);
        }
        stored.sort_by(|left, right| left.id.cmp(&right.id));
        let [corrupt, healthy]: [Agent; 2] = stored.try_into().unwrap();
        let agents = fixture.database.collection::<Document>("agents");
        let corrupt_id = doc! {"_id": corrupt.id.as_str()};
        assert_eq!(
            agents
                .update_one(
                    corrupt_id.clone(),
                    doc! {"$set": {"runtime_attachment": "invalid-evidence"}}
                )
                .await
                .unwrap()
                .modified_count,
            1
        );
        assert_eq!(fixture.reconcile_connections(&routing).await, 1);
        assert!(harness
            .registry
            .resolve(&Harness::target(&corrupt))
            .is_none());
        assert!(harness
            .registry
            .resolve(&Harness::target(&healthy))
            .is_some());
        let row = agents.find_one(corrupt_id).await.unwrap().unwrap();
        assert_eq!(
            row.get_str("runtime_attachment").unwrap(),
            "invalid-evidence"
        );
        fixture.database.drop().await.unwrap();
    }

    #[derive(Clone, Copy)]
    enum ExistingOpenPin {
        Matching,
        MissingProvenance,
        DifferentBoot,
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
    async fn c3_existing_pin_requires_majority_confirmation_before_open() {
        exercise_existing_open_pin(ExistingOpenPin::Matching).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_existing_pin_refuses_missing_or_changed_provenance() {
        exercise_existing_open_pin(ExistingOpenPin::MissingProvenance).await;
        exercise_existing_open_pin(ExistingOpenPin::DifferentBoot).await;
    }

    async fn exercise_existing_open_pin(pin: ExistingOpenPin) {
        use layer3_adapter::codex::{render_open_agent_plan, CodexConfig};
        use layer3_adapter::wire::v4::WorktreeTarget;
        use layer3_adapter::AgentHomeRequest;
        use mongodb::bson::serialize_to_bson;
        use mongodb::options::ClientOptions;

        let fail_commit = matches!(pin, ExistingOpenPin::Matching);
        let fixture_uri = if fail_commit {
            "CHRONO_TEST_MONGODB_FAILPOINT_URI"
        } else {
            "CHRONO_TEST_MONGODB_URI"
        };
        let uri = std::env::var(fixture_uri).expect(fixture_uri);
        let app = format!("c3-pin-{}", uuid::Uuid::new_v4().simple());
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let pin_client = mongodb::Client::with_options(options).unwrap();
        let skills = Arc::new(HeldSkillResolution::default());
        let fixture =
            StartupFixture::with_client(skills.clone(), 8, &uri, Some(pin_client), false, false)
                .await;
        let harness = &fixture.harness;
        let agent = harness.admit("unconfirmed-existing-pin", Vec::new()).await;
        let lease = fixture.admitted_lease(&agent.id).await;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let sandbox = harness
            .store
            .get_sandbox(&agent.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let workspace = harness
            .store
            .get_workspace(&agent.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let worktree = harness
            .store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let home = AgentHomeRequest::new(
            key.as_str(),
            crate::sandbox::runtime_mapping::runtime_options(&agent, &sandbox, &worktree),
            &agent.profile.content.system_prompt,
            Vec::new(),
        );
        let payload = render_open_agent_plan(
            &home,
            WorktreeTarget {
                workspace: workspace.name,
                name: worktree.name,
            },
            workspace.resolved_commit.unwrap(),
            &CodexConfig::default(),
        )
        .unwrap();
        let state = harness
            .adapter
            .runtime_status(&harness.runtime)
            .await
            .unwrap();
        let provenance = MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: state.sandbox_id,
                generation: state.generation,
                home_identity: state.home_identity,
                boot_id: if matches!(pin, ExistingOpenPin::DifferentBoot) {
                    format!("previous-{}", state.boot_id)
                } else {
                    state.boot_id
                },
            },
            workspace_id: Some(agent.workspace_id.to_string()),
        };
        let mut pinned = doc! {"startup_open_payload": serialize_to_bson(&payload).unwrap()};
        if !matches!(pin, ExistingOpenPin::MissingProvenance) {
            pinned.insert(
                "startup_open_provenance",
                serialize_to_bson(&provenance).unwrap(),
            );
        }
        let agents = fixture.database.collection::<Document>("agents");
        let (mut received, _release) = harness
            .backend
            .pause_open_agent_complete_reply(&harness.runtime, key.as_str());
        let routing = DispatchRouting::fixture();
        let route = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = route.work_scope().unwrap();
        let now = SystemTime::now();
        let candidates = fixture.worker.due_work_in(now, 1, &scope).await.unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].id, agent.id);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
        let admin = fixture.database.client().database("admin");
        let run = fixture
            .worker
            .run_scheduled_outcome_in(&candidates[0], now, &attempt, &routing);
        let inject = async {
            skills.started.notified().await;
            // Seed the identical material after the worker observes an empty
            // slot, as though its guarded pin raced an earlier acknowledgement.
            let seeded = agents
                .update_one(
                    doc! {"_id": agent.id.as_str(), "startup_open_payload": {"$exists": false}},
                    doc! {"$set": &pinned},
                )
                .await
                .unwrap();
            assert_eq!(seeded.modified_count, 1);
            let armed = if fail_commit {
                Some(admin
                .run_command(doc! {
                    "configureFailPoint": "failCommand", "mode": {"times": 20_i32},
                    "data": {
                        "failCommands": ["commitTransaction"], "appName": &app,
                        "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                            "errmsg": "injected pin acknowledgement loss"},
                    },
                })
                .await
                .unwrap())
            } else {
                None
            };
            skills.release.notify_one();
            armed
        };
        let result =
            tokio::time::timeout(Duration::from_secs(10), async { tokio::join!(run, inject) })
                .await;
        let disarmed = if fail_commit {
            Some(
                admin
                    .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
                    .await
                    .unwrap(),
            )
        } else {
            None
        };
        let (outcome, armed) = result.expect("an unconfirmed or invalid pin must stop before Open");
        let error = outcome.unwrap_err().into_compatibility();
        if let (Some(armed), Some(disarmed)) = (armed, disarmed) {
            let count = |response: &Document| {
                response
                    .get_i64("count")
                    .or_else(|_| response.get_i32("count").map(i64::from))
                    .unwrap()
            };
            assert!(count(&disarmed) > count(&armed));
            assert!(matches!(error,
                SandboxStoreError::Unavailable(message) if message.contains("outcome is unconfirmed")
            ));
        } else {
            assert!(matches!(error,
                SandboxStoreError::Corrupt(message) if message.contains("missing or conflicting provenance")
            ));
        }
        assert!(matches!(
            received.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        let stored = harness.stored(&agent.id).await;
        assert_eq!(stored.status, AgentStatus::Starting);
        assert_eq!(stored.work.attempts, agent.work.attempts);
        assert!(fixture.effects.ready.lock().unwrap().is_empty());
        let row = agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.get("startup_open_payload"),
            pinned.get("startup_open_payload")
        );
        assert_eq!(
            row.get("startup_open_provenance"),
            pinned.get("startup_open_provenance")
        );
        fixture.database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_agent_startup_mutation_rechecks_database_time() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("C3 MongoDB replica set fixture is required");
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let database = client.database(&format!("c3_timing_{}", uuid::Uuid::new_v4().simple()));
        let agents = database.collection::<Document>("agents");
        let now = database
            .run_command(doc! {"hello": 1})
            .await
            .unwrap()
            .get_datetime("localTime")
            .unwrap()
            .timestamp_millis();
        agents
            .insert_many([
                doc! {"_id": "lease-expires", "status": "starting", "op_lease": {
                    "op_fence": 1_i64, "lease_until_ms": now + 2_000, "deadline_at_ms": i64::MAX,
                }},
                doc! {"_id": "execution-expired", "status": "starting", "op_lease": {
                    "op_fence": 1_i64, "lease_until_ms": i64::MAX, "deadline_at_ms": now - 1,
                }},
            ])
            .await
            .unwrap();
        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let mut prior_read = StartupTiming::Executing.clock_filter();
        prior_read.insert("_id", "lease-expires");
        assert!(agents
            .find_one(prior_read)
            .session(&mut session)
            .await
            .unwrap()
            .is_some());
        tokio::time::sleep(Duration::from_millis(2_000)).await;
        for id in ["lease-expires", "execution-expired"] {
            assert_eq!(
                transition_with_fence_where(
                    &agents,
                    &mut session,
                    id,
                    1,
                    "starting",
                    StartupTiming::Executing.clock_filter(),
                    doc! {"$set": {"startup_open_payload": "fixture"}},
                )
                .await
                .unwrap(),
                TransitionOutcome::Superseded
            );
        }
        assert_eq!(
            transition_with_fence_where(
                &agents,
                &mut session,
                "execution-expired",
                1,
                "starting",
                StartupTiming::ExecutionExpired.clock_filter(),
                doc! {"$set": {"op_lease.phase": "fencing_rollback"}},
            )
            .await
            .unwrap(),
            TransitionOutcome::Applied
        );
        assert_eq!(
            transition_with_fence_where(
                &agents,
                &mut session,
                "execution-expired",
                1,
                "starting",
                StartupTiming::RollingBack.clock_filter(),
                doc! {"$set": {"status": "failed"}},
            )
            .await
            .unwrap(),
            TransitionOutcome::Applied
        );
        session.commit_transaction().await.unwrap();
        assert_eq!(
            agents
                .count_documents(doc! {"startup_open_payload": {"$exists": true}})
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            agents
                .count_documents(doc! {"op_lease.op_fence": 1_i64})
                .await
                .unwrap(),
            2
        );
        database.drop().await.unwrap();
    }

    #[derive(Default)]
    struct HeldSkillResolution {
        started: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }

    #[async_trait::async_trait]
    impl AgentSkillResolver for HeldSkillResolution {
        async fn resolve(
            &self,
            _: &Sandbox,
            references: &[SkillRef],
        ) -> Result<Vec<ResolvedAgentSkill>, AgentSkillResolutionError> {
            assert!(references.is_empty());
            self.started.notify_one();
            self.release.notified().await;
            Ok(Vec::new())
        }

        fn runtime_skills(
            &self,
            material: &[ResolvedAgentSkill],
        ) -> Result<Vec<AgentSkill>, AgentSkillResolutionError> {
            EmptyAgentSkillResolver.runtime_skills(material)
        }
    }

    fn withdrawable_routing() -> (Arc<ShardRouter>, DispatchRouting) {
        let (router, routing) = DispatchRouting::standalone(MEMBER.into());
        let now = tokio::time::Instant::now();
        router
            .replace_membership(
                &MembershipUpdate::Confirmed(ConfirmedMembership {
                    sequence: 1,
                    routing_generation: 1,
                    membership: Membership {
                        now_ms: 0,
                        members: vec![Member {
                            instance_id: MEMBER.into(),
                            protocol: PROTOCOL_VERSION,
                            relay_address: "http://fixture.invalid".into(),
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
        (router, routing)
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_discovery_pages_past_refused_receiver_with_control_load() {
        let fixture = StartupFixture::with_capacity(Arc::new(EmptyAgentSkillResolver), 1).await;
        let mut agents = [
            fixture.harness.admit("page-one", Vec::new()).await,
            fixture.harness.admit("page-two", Vec::new()).await,
        ];
        agents.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        let [refused, eligible] = &agents;
        let control_id = AgentId::generate();
        fixture
            .effects
            .controls
            .lock()
            .unwrap()
            .push((control_id.clone(), eligible.sandbox_id.clone()));
        let eligible_target = AgentPlacementTarget {
            agent_id: eligible.id.clone(),
            sandbox_id: eligible.sandbox_id.clone(),
        };
        let _held = fixture
            .coordinator
            .acquire_target(&eligible_target)
            .await
            .unwrap()
            .unwrap();
        let routing = DispatchRouting::fixture();
        let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = placement.work_scope().unwrap();
        let worker = &fixture.worker;
        let now = SystemTime::now();

        let initial = worker.due_work_in(now, 2, &scope).await.unwrap();
        assert_eq!(initial.len(), 2);
        assert_eq!(initial[0].id, control_id);
        assert_eq!(initial[1].id, refused.id);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&refused.id));
        assert_eq!(
            worker
                .run_scheduled_outcome_in(&initial[1], now, &attempt, &routing)
                .await
                .unwrap(),
            ScheduleOutcome::Idle
        );
        assert_eq!(
            fixture.admitted_lease(&refused.id).await.owner_member,
            "unclaimed"
        );

        let reassigned = WorkScope {
            placement_revision: scope.placement_revision + 1,
            ..scope
        };
        let restarted = worker.due_work_in(now, 2, &reassigned).await.unwrap();
        assert_eq!(restarted[1].id, refused.id);
        let next = worker.due_work_in(now, 2, &reassigned).await.unwrap();
        assert_eq!(next.len(), 2);
        assert_eq!(next[0].id, control_id);
        assert_eq!(next[1].id, eligible.id);

        let control_only = worker.due_work_in(now, 1, &scope).await.unwrap();
        assert_eq!(control_only[0].id, control_id);
        let startup_only = worker.due_work_in(now, 1, &scope).await.unwrap();
        assert_eq!(startup_only[0].id, refused.id);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&eligible.id));
        let current = worker.due_work_in(now, 2, &scope).await.unwrap();
        assert_eq!(current[1].id, eligible.id);
        assert_eq!(
            worker
                .run_scheduled_outcome_in(&current[1], now, &attempt, &routing)
                .await
                .unwrap(),
            ScheduleOutcome::Completed
        );
        assert_eq!(
            fixture.harness.stored(&eligible.id).await.status,
            AgentStatus::Ready
        );
        fixture.database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_withdrawn_scope_cannot_start_open() {
        let skills = Arc::new(HeldSkillResolution::default());
        let StartupFixture {
            database,
            harness,
            worker,
            effects,
            ..
        } = StartupFixture::new(skills.clone()).await;
        let admitted = harness.admit("withdrawn-scope", Vec::new()).await;
        let (router, routing) = withdrawable_routing();
        let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = placement.work_scope().unwrap();
        let now = SystemTime::now();
        let candidates = worker.due_work_in(now, 1, &scope).await.unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].id, admitted.id);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&admitted.id));
        let run = worker.run_scheduled_outcome_in(&candidates[0], now, &attempt, &routing);
        let withdraw = async {
            skills.started.notified().await;
            router.drain();
            skills.release.notify_one();
        };
        let (outcome, ()) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(run, withdraw)
        })
        .await
        .expect("the scoped worker must claim the Agent before withdrawal");
        assert_eq!(outcome.unwrap(), ScheduleOutcome::Idle);
        assert_eq!(
            harness.stored(&admitted.id).await.status,
            AgentStatus::Starting
        );
        let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert!(snapshot.agents.is_empty());
        assert!(snapshot.worktrees.is_empty());
        assert!(effects.ready.lock().unwrap().is_empty());
        let agent_row = database
            .collection::<Document>("agents")
            .find_one(doc! {"_id": admitted.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert!(!agent_row.contains_key("startup_open_payload"));
        database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_withdrawn_scope_cannot_publish_an_open_receipt() {
        let fixture = StartupFixture::new(Arc::new(EmptyAgentSkillResolver)).await;
        let harness = &fixture.harness;
        let worker = &fixture.worker;
        let admitted = harness
            .admit("open-reply-after-withdrawal", Vec::new())
            .await;
        let lease = fixture.admitted_lease(&admitted.id).await;
        let key = lease
            .effect_keys(admitted.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let (settled, release) = harness
            .backend
            .pause_open_agent_complete_reply(&harness.runtime, key.as_str());
        let (router, routing) = withdrawable_routing();
        let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = placement.work_scope().unwrap();
        let now = SystemTime::now();
        let candidates = worker.due_work_in(now, 1, &scope).await.unwrap();
        let [candidate] = candidates.as_slice() else {
            panic!("expected one startup candidate");
        };
        assert_eq!(candidate.id, admitted.id);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&admitted.id));
        let run = worker.run_scheduled_outcome_in(candidate, now, &attempt, &routing);
        let outcome = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::pin!(run);
            tokio::select! {
                settled = settled => settled.expect("Open must commit before withdrawal"),
                result = &mut run => panic!("startup finished before the receiver paused: {result:?}"),
            }
            router.drain();
            release.send(()).expect("the receiver must still await release");
            run.await.unwrap()
        })
        .await
        .expect("the scoped worker must relinquish the delayed reply");
        assert_eq!(outcome, ScheduleOutcome::Idle);
        let stored = harness.stored(&admitted.id).await;
        assert_eq!(stored.status, AgentStatus::Starting);
        assert!(stored.conversation.conversation_id.is_none());
        let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert_eq!(snapshot.agents.len(), 1);
        assert_eq!(snapshot.worktrees.len(), 1);
        assert!(fixture.effects.ready.lock().unwrap().is_empty());
        fixture.database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_stale_receiver_fence_relinquishes_startup() {
        let StartupFixture {
            database,
            harness,
            worker,
            effects,
            ..
        } = StartupFixture::new(Arc::new(EmptyAgentSkillResolver)).await;
        let admitted = harness.admit("stale-receiver", Vec::new()).await;
        let state = harness
            .adapter
            .runtime_status(&harness.runtime)
            .await
            .unwrap();
        let key = layer2_core::DeterministicKeyTree::new(admitted.id.as_str(), "fixture-stop", 2)
            .supervisor_operation_key("stop_agent");
        let stop = StopAgentRequest::new_v4(
            2,
            StopAgentPayload {
                rt_op_id: key.to_string(),
                slot: AgentSlot::new(admitted.id.to_string()),
            },
            MutationProvenance {
                originating_fence: 2,
                runtime: RuntimeIdentity {
                    sandbox_id: state.sandbox_id,
                    generation: state.generation,
                    home_identity: state.home_identity,
                    boot_id: state.boot_id,
                },
                workspace_id: Some(admitted.workspace_id.to_string()),
            },
        );
        let receipt = harness
            .adapter
            .stop_agent(&harness.runtime, &stop)
            .await
            .unwrap();
        assert_eq!(receipt.receipt.live_processes, 0);

        let routing = DispatchRouting::fixture();
        let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = placement.work_scope().unwrap();
        let now = SystemTime::now();
        let candidates = worker.due_work_in(now, 1, &scope).await.unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].id, admitted.id);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&admitted.id));
        let outcome = worker
            .run_scheduled_outcome_in(&candidates[0], now, &attempt, &routing)
            .await
            .unwrap();
        assert_eq!(outcome, ScheduleOutcome::Idle);
        let agent = harness.stored(&admitted.id).await;
        assert_eq!(agent.status, AgentStatus::Starting);
        assert_eq!(agent.work.attempts, admitted.work.attempts);
        let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert!(snapshot.agents.is_empty());
        assert!(snapshot.worktrees.is_empty());
        assert!(effects.ready.lock().unwrap().is_empty());
        database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_delete_during_open_never_resurrects() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("C3 MongoDB replica set fixture is required");
        let fixture = StartupFixture::with_client(
            Arc::new(EmptyAgentSkillResolver),
            8,
            &uri,
            None,
            true,
            false,
        )
        .await;
        let harness = &fixture.harness;
        let worker = &fixture.worker;
        let admitted = harness.admit("delete-during-open", Vec::new()).await;
        let startup = fixture.admitted_lease(&admitted.id).await;
        let open_key = startup
            .effect_keys(admitted.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let (settled, release) = harness
            .backend
            .pause_open_agent_complete_reply(&harness.runtime, open_key.as_str());
        let routing = DispatchRouting::fixture();
        let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = placement.work_scope().unwrap();
        let now = SystemTime::now();
        let candidates = worker.due_work_in(now, 2, &scope).await.unwrap();
        let [candidate] = candidates.as_slice() else {
            panic!("expected one startup candidate");
        };
        assert_eq!(candidate.id, admitted.id);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&admitted.id));
        let opening = worker.run_scheduled_outcome_in(candidate, now, &attempt, &routing);
        tokio::time::timeout(Duration::from_secs(15), async {
            tokio::pin!(opening);
            tokio::select! {
                result = &mut opening => panic!("startup finished before its reply was held: {result:?}"),
                settled = settled => settled.expect("the receiver must commit Open"),
            }
            let opened = harness.backend.snapshot(&harness.runtime).await.unwrap();
            assert_eq!(opened.agents.len(), 1);
            assert_eq!(opened.worktrees.len(), 1);

            let current = harness.stored(&admitted.id).await;
            assert_eq!(current.status, AgentStatus::Starting);
            assert!(matches!(
                harness.store.schedule_agent_delete(AgentDeleteRequest {
                    target: AgentControlTarget::from(&current),
                    requested_at: rfc3339_at(SystemTime::now()),
                }).await.unwrap(),
                layer2_core::sandbox::store::AgentControlResult::Scheduled(agent)
                    if agent.status == AgentStatus::Deleting
            ));
            let delete = fixture.admitted_lease(&admitted.id).await;
            assert!(delete.op_fence > startup.op_fence);
            assert_eq!(delete.op_kind, layer2_core::sandbox::lifecycle::MajorOpKind::DeleteAgent);
            let now = SystemTime::now();
            let candidates = worker.due_work_in(now, 2, &scope).await.unwrap();
            let [candidate] = candidates.as_slice() else {
                panic!("expected one Delete candidate");
            };
            assert_eq!(candidate.id, admitted.id);
            assert_eq!(
                worker.run_scheduled_outcome_in(candidate, now, &attempt, &routing).await.unwrap(),
                ScheduleOutcome::Completed
            );
            let deleted = harness.stored(&admitted.id).await;
            assert_eq!(deleted.status, AgentStatus::Deleted);

            release.send(()).expect("the Open reply must still be held");
            assert_eq!(opening.await.unwrap(), ScheduleOutcome::Idle);
            assert_eq!(harness.stored(&admitted.id).await, deleted);
        })
        .await
        .expect("Delete must settle before the delayed Open reply is delivered");

        let deleted = harness.stored(&admitted.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert!(deleted.conversation.conversation_id.is_none());
        assert!(fixture.effects.ready.lock().unwrap().is_empty());
        let row = fixture
            .database
            .collection::<Document>("agents")
            .find_one(doc! {"_id": admitted.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert!(row.contains_key("agent_delete_finality"));
        assert!(!row.contains_key("startup_ready_receipt"));
        let worktree = harness
            .store
            .get_worktree(&admitted.worktree_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(worktree.status, WorktreeStatus::Removed);
        let physical = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert!(physical.agents.is_empty());
        assert!(physical.worktrees.is_empty());
        fixture.database.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c3_open_complete_lost_reply_one_session() {
        let StartupFixture {
            database,
            coordinator,
            harness,
            worker,
            effects,
        } = StartupFixture::new(Arc::new(EmptyAgentSkillResolver)).await;
        let admitted = harness.admit("open-reply-loss", Vec::new()).await;
        let agents = database.collection::<Document>("agents");
        let row = agents
            .find_one(doc! {"_id": admitted.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
            mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
                .unwrap();
        let key = lease
            .effect_keys(admitted.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        harness
            .backend
            .lose_next_lifecycle_response(&harness.runtime, key.as_str());
        let routing = DispatchRouting::fixture();
        let route = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = route.work_scope().unwrap();
        let now = SystemTime::now();
        let candidates = worker.due_work_in(now, 1, &scope).await.unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].id, admitted.id);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&admitted.id));
        let first_attempt = worker
            .run_scheduled_outcome_in(&candidates[0], now, &attempt, &routing)
            .await
            .unwrap();
        assert_eq!(first_attempt, ScheduleOutcome::Completed);
        assert_eq!(
            harness.stored(&admitted.id).await.status,
            AgentStatus::Starting
        );
        let scheduled = agents
            .find_one(doc! {"_id": admitted.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let retry: layer2_core::sandbox::lifecycle::ActiveOpLease =
            mongodb::bson::deserialize_from_document(
                scheduled.get_document("op_lease").unwrap().clone(),
            )
            .unwrap();
        let pinned: layer3_adapter::wire::v4::OpenAgentCompletePayload =
            mongodb::bson::deserialize_from_document(
                scheduled
                    .get_document("startup_open_payload")
                    .unwrap()
                    .clone(),
            )
            .unwrap();
        let pinned_digest = layer2_core::profiles::content_digest(&pinned).unwrap();
        let pinned_provenance = scheduled.get_document("startup_open_provenance").unwrap();
        let provenance: MutationProvenance =
            mongodb::bson::deserialize_from_document(pinned_provenance.clone()).unwrap();
        assert_eq!(provenance.originating_fence, lease.originating_fence());
        assert_eq!(
            provenance.workspace_id,
            Some(admitted.workspace_id.to_string())
        );
        let ready_at =
            mongodb::bson::DateTime::parse_rfc3339_str(scheduled.get_str("work_ready_at").unwrap())
                .unwrap()
                .timestamp_millis();
        assert!(retry.lease_until_ms <= ready_at);
        assert!(ready_at <= lease.deadline_at_ms);
        assert_eq!(retry.deadline_at_ms, lease.deadline_at_ms);
        assert_eq!(
            retry.effect_keys(admitted.id.as_str()),
            lease.effect_keys(admitted.id.as_str())
        );
        let first = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert_eq!(first.agents.len(), 1);
        assert_eq!(first.worktrees.len(), 1);
        assert!(effects.ready.lock().unwrap().is_empty());
        // The receiver drops a reply only when it physically executes the
        // effect. A replay of the admitted operation returns its saved receipt.
        harness
            .backend
            .lose_next_lifecycle_response(&harness.runtime, key.as_str());
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                tokio::time::sleep(Duration::from_millis(100)).await;
                coordinator.maintain().await.unwrap();
                let outcome = worker
                    .run_scheduled_outcome_in(&candidates[0], SystemTime::now(), &attempt, &routing)
                    .await
                    .unwrap();
                if outcome == ScheduleOutcome::Completed {
                    break;
                }
            }
        })
        .await
        .expect("the admitted open must become eligible for its retry");
        let ready = harness.stored(&admitted.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        assert_eq!(ready.conversation.runtime_generation, Some(1));
        let ready_row = agents
            .find_one(doc! {"_id": admitted.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let witness = ready_row.get_document("startup_ready_receipt").unwrap();
        assert_eq!(
            witness.get_str("open_request_sha256").unwrap(),
            pinned_digest.as_str()
        );
        assert_eq!(
            witness.get_document("open_provenance").unwrap(),
            pinned_provenance
        );
        assert!(!ready_row.contains_key("startup_open_payload"));
        assert!(!ready_row.contains_key("startup_open_provenance"));
        let replay = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert_eq!(replay.agents, first.agents);
        assert_eq!(replay.worktrees, first.worktrees);
        let worktree = harness
            .store
            .get_worktree(&ready.worktree_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(worktree.status, WorktreeStatus::Ready);
        assert_eq!(
            worktree.branch,
            first.worktrees.values().next().unwrap().branch
        );
        assert_eq!(
            ready.conversation.conversation_id.as_deref(),
            first.agents.values().next().map(|id| id.0.as_ref())
        );
        let logs = harness.store.agent_log(&ready.id, 0, 32).await.unwrap();
        assert_eq!(
            logs.iter()
                .filter(|entry| matches!(
                    &entry.kind,
                    AgentLogKind::StatusChanged {
                        to: AgentStatus::Ready,
                        ..
                    }
                ))
                .count(),
            1
        );
        let events = harness
            .store
            .sandbox_events(&ready.sandbox_id, 0, 32)
            .await
            .unwrap();
        let expected = layer2_core::sandbox::SandboxEventKind::AgentStatusChanged {
            agent_id: ready.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        };
        assert_eq!(
            events.iter().filter(|event| event.kind == expected).count(),
            1
        );
        {
            let receipts = effects.ready.lock().unwrap();
            assert_eq!(receipts.len(), 1);
            assert_eq!(receipts[0].effect_key, key.as_str());
            assert_eq!(receipts[0].open_request_sha256, pinned_digest);
        }
        database.drop().await.unwrap();
    }
}

pub(crate) mod context_overlap_fixture;
mod fixture_store;
use fixture_store::FixtureStore;
mod active_recovery_tests;
mod cleanup_contention_tests;
mod cleanup_scheduling_tests;
mod connection_contention_tests;
mod connection_failure_tests;
mod create_completion_tests;
mod first_message_contention_tests;
mod first_message_publication_tests;
mod ledger_hold_tests;
mod lifecycle_connection_tests;
mod lifecycle_failure_tests;
mod open_publication_recovery_tests;
mod ownership_pacing_tests;
mod prepared_pair_tests;
mod retired_runtime_tests;
mod runtime_attachment_tests;
mod sdk_conformance_tests;
mod settings_replay_tests;
mod sign_in_tests;
mod skill_home;
mod skill_material_tests;
mod skill_publication_contention_tests;
mod staged_connection_tests;
mod startup_failure_tests;
mod startup_hold_tests;
mod startup_publication_tests;
mod startup_scheduling_tests;
mod warm_handoff_tests;
mod work_retry_policy_tests;
mod workspace_removal_tests;
mod worktree_recovery_tests;

struct Harness<S = InMemorySandboxStore> {
    store: Arc<S>,
    worker: Arc<AgentWorker>,
    registry: Arc<LiveAgentRegistry>,
    backend: InMemoryHostedBackend,
    adapter: Arc<dyn SandboxAdapter>,
    runtime: RuntimeHandle,
    workspace: Workspace,
    now: SystemTime,
    updates: Arc<DurableAgentUpdateRecorder>,
}

impl Harness {
    async fn new(skills: Arc<dyn AgentSkillResolver>) -> Self {
        Self::with_generation(skills, 1).await
    }

    async fn with_upgrade_support(skills: Arc<dyn AgentSkillResolver>) -> Self {
        Self::with_store_services_home(
            Arc::new(InMemorySandboxStore::default()),
            skills,
            1,
            None,
            true,
        )
        .await
    }

    async fn with_generation(skills: Arc<dyn AgentSkillResolver>, generation: u64) -> Self {
        Self::with_store(
            Arc::new(InMemorySandboxStore::default()),
            skills,
            generation,
        )
        .await
    }
}

impl<S: FixtureStore> Harness<S> {
    async fn run_scoped_startup(
        &self,
        routing: &crate::agent_manager::shard_router::DispatchRouting,
        id: &AgentId,
    ) -> Option<crate::sandbox::agent_worker::ScheduleOutcome> {
        use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};

        let now = SystemTime::now();
        let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let scope = placement.work_scope().unwrap();
        let candidates = self.worker.due_work_in(now, 8, &scope).await.unwrap();
        let candidate = candidates.iter().find(|candidate| &candidate.id == id)?;
        Some(
            self.worker
                .run_scheduled_outcome_in(
                    candidate,
                    now,
                    &LifecycleAttempt::new(Phase::Execution, Some(id)),
                    routing,
                )
                .await
                .unwrap(),
        )
    }

    async fn with_store(
        store: Arc<S>,
        skills: Arc<dyn AgentSkillResolver>,
        generation: u64,
    ) -> Self {
        Self::with_store_services(store, skills, generation, None).await
    }

    async fn with_store_services(
        store: Arc<S>,
        skills: Arc<dyn AgentSkillResolver>,
        generation: u64,
        services: Option<Vec<ServiceId>>,
    ) -> Self {
        Self::with_store_services_home(store, skills, generation, services, false).await
    }
    async fn with_store_services_home(
        store: Arc<S>,
        skills: Arc<dyn AgentSkillResolver>,
        generation: u64,
        services: Option<Vec<ServiceId>>,
        persistent_home: bool,
    ) -> Self {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_788_537_600);
        let stamp = rfc3339_at(now);
        let owner = SubjectId::new("owner");
        let sandbox_id = SandboxId::generate();
        let mut sandbox = sandbox(&sandbox_id, owner.clone(), &stamp);
        if let Some(mut services) = services {
            services.sort();
            sandbox.credential.reaches = services.clone();
            sandbox.profile.content.nyxid_services = services;
            sandbox.profile.digest =
                layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
        }
        let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let adapter = Arc::new(skill_home::attach(adapter, &mut sandbox));
        let runtime = adapter
            .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
                generation,
                sandbox_spec(&sandbox),
            ))
            .await
            .unwrap();
        let status = adapter.runtime_status(&runtime).await.unwrap();
        let workspace_id = WorkspaceId::generate();
        let rt_op_id =
            layer2_core::DeterministicKeyTree::new(sandbox_id.as_str(), "fixture-bootstrap", 1)
                .supervisor_operation_key("bootstrap_runtime");
        let receipt = adapter
            .bootstrap_runtime(
                &runtime,
                &BootstrapRuntimeRequest::new_v4(
                    1,
                    BootstrapRuntimePayload {
                        rt_op_id: rt_op_id.to_string(),
                        credential: CredentialPlan {
                            value: RuntimeCredential::new("opaque-sandbox-key"),
                            custody_generation: Some(3),
                            github_route: None,
                        },
                        install: CommandPlan {
                            commands: Vec::new(),
                            timeout_seconds: 10,
                            total_timeout_seconds: 10,
                            output_limit_bytes: 1024,
                        },
                        default_workspace: WorkspacePlan {
                            workspace_id: workspace_id.to_string(),
                            name: "project".into(),
                            source: AdapterWorkspaceSource::Init,
                            clone_depth: 1,
                            repository_connection_id: None,
                        },
                    },
                    MutationProvenance {
                        originating_fence: 1,
                        runtime: RuntimeIdentity {
                            sandbox_id: status.sandbox_id,
                            generation: status.generation,
                            home_identity: status.home_identity,
                            boot_id: status.boot_id.clone(),
                        },
                        workspace_id: None,
                    },
                ),
            )
            .await
            .unwrap()
            .receipt
            .default_workspace;
        if !persistent_home {
            sandbox.lifecycle.home = None;
        }
        sandbox.runtime = Some(RuntimeBinding {
            boot_id: persistent_home.then_some(status.boot_id),
            provision_generation: Some(generation),
            runtime_id: runtime.0.clone(),
            runtime_version: CodexSandboxSpec::default().deployment.image.uri,
            bound_at: stamp.clone(),
        });
        sandbox.lifecycle.runtime_generation_high_water = generation;
        store.create_sandbox(sandbox).await.unwrap();

        let workspace = workspace(
            workspace_id,
            sandbox_id,
            owner,
            receipt.path,
            receipt.resolved_commit,
            &stamp,
        );
        store.create_workspace(workspace.clone()).await.unwrap();

        let registry = Arc::new(LiveAgentRegistry::default());
        let operations = AgentOperationService::new(store.clone(), registry.clone());
        let updates = DurableAgentUpdateRecorder::new(store.clone());
        let dependencies = AgentWorkerDependencies {
            store: store.clone(),
            adapter: adapter.clone(),
            skills,
            registry: registry.clone(),
            updates: updates.clone(),
            operations,
        };
        let mut config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
        config.lease_duration = Duration::from_secs(30);
        config.retry_delay = Duration::from_secs(1);
        config.open_timeout = Duration::from_secs(2);
        let worker = AgentWorker::new(dependencies, config);
        Self {
            store,
            worker,
            registry,
            backend,
            adapter,
            runtime,
            workspace,
            now,
            updates,
        }
    }

    async fn admit(&self, key: &str, skills: Vec<SkillRef>) -> Agent {
        self.admit_with_first_message(key, skills, None).await
    }

    async fn admit_with_first_message(
        &self,
        key: &str,
        skills: Vec<SkillRef>,
        first_message: Option<&str>,
    ) -> Agent {
        let stamp = rfc3339_at(self.now);
        let result = self
            .store
            .admit_agent(AgentAdmission {
                binding: None,
                created_by: None,
                owner: self.workspace.owner.clone(),
                workspace_id: self.workspace.id.clone(),
                agent_id: AgentId::generate(),
                worktree_id: WorktreeId::generate(),
                profile: agent_profile(skills),
                capabilities: RuntimeCapabilities::new([
                    RuntimeCapability::Conversation,
                    RuntimeCapability::Steer,
                    RuntimeCapability::Interrupt,
                    RuntimeCapability::Usage,
                    RuntimeCapability::Resources,
                ]),
                title: None,
                first_message: first_message
                    .map(|text| FirstMessageRecord::new(key, text, stamp.clone()).unwrap()),
                origin: AgentOrigin::Manual,
                creation_key: key.into(),
                event_at: stamp,
            })
            .await
            .unwrap();
        match result {
            AgentAdmissionResult::Created(creation) => creation.agent,
            AgentAdmissionResult::Existing(_) => panic!("expected fresh admission"),
        }
    }

    async fn run(&self, id: &AgentId, now: SystemTime) {
        let started = tokio::time::Instant::now();
        let mut at = now;
        for attempt in 1..=250 {
            if self.worker.run_one(id, at).await.unwrap() {
                return;
            }
            if attempt == 250 {
                let agent = self.stored(id).await;
                panic!(
                    "agent {id:?} did no work: step={:?} ready_at={:?} lease={:?} now={now:?} elapsed={:?} attempts={attempt}",
                    agent.work.step,
                    agent.work.ready_at,
                    agent.work.lease,
                    started.elapsed()
                );
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            at = now + started.elapsed();
        }
    }

    async fn drive_ready(&self, id: &AgentId) -> Agent {
        for _ in 0..5 {
            self.run(id, self.now).await;
        }
        let agent = self.stored(id).await;
        assert_eq!(agent.status, AgentStatus::Ready);
        assert_eq!(agent.work.step, AgentWorkStep::None);
        agent
    }

    async fn stored(&self, id: &AgentId) -> Agent {
        self.store.get_agent(id).await.unwrap().unwrap()
    }
}

impl Harness {
    fn target(agent: &Agent) -> LiveAgentTarget {
        LiveAgentTarget {
            agent_id: agent.id.clone(),
            conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            runtime_generation: agent.conversation.runtime_generation.unwrap(),
        }
    }

    fn replace_input(
        &self,
        agent: &Agent,
        authority_fence: u64,
        input: ConversationInputSender,
    ) -> mpsc::Sender<ConversationUpdate> {
        let (updates, receiver) = mpsc::channel(4);
        let attachment = self
            .registry
            .attach(
                agent.id.clone(),
                agent.conversation.conversation_id.clone().unwrap(),
                agent.conversation.runtime_generation.unwrap(),
                authority_fence,
                RuntimeCapabilities::new([RuntimeCapability::Conversation]),
                input,
                receiver,
                Arc::new(NoopRecorder),
            )
            .unwrap();
        self.registry.publish_and_activate(&attachment).unwrap();
        updates
    }
}

#[derive(Default)]
struct ScriptedSkills {
    results: Mutex<VecDeque<Result<Vec<AgentSkill>, AgentSkillResolutionError>>>,
    locators: Mutex<VecDeque<Vec<String>>>,
    calls: AtomicUsize,
}

impl ScriptedSkills {
    fn new(
        results: impl IntoIterator<Item = Result<Vec<AgentSkill>, AgentSkillResolutionError>>,
    ) -> Arc<Self> {
        let results: VecDeque<_> = results.into_iter().collect();
        let locators = results
            .iter()
            .filter_map(|result| result.as_ref().ok())
            .map(|skills| {
                skills
                    .iter()
                    .map(|skill| skill.source_url.clone())
                    .collect()
            })
            .collect();
        Arc::new(Self {
            results: Mutex::new(results),
            locators: Mutex::new(locators),
            calls: AtomicUsize::new(0),
        })
    }
}

#[async_trait::async_trait]
impl AgentSkillResolver for ScriptedSkills {
    async fn resolve(
        &self,
        _sandbox: &Sandbox,
        _references: &[SkillRef],
    ) -> Result<Vec<ResolvedAgentSkill>, AgentSkillResolutionError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
            .expect("scripted skill result")
            .map(|skills| {
                skills
                    .into_iter()
                    .map(|skill| ResolvedAgentSkill {
                        source: SkillSource::Ornn,
                        id: SkillId::new(skill.id),
                        name: skill.name,
                        version: skill.version.expect("resolved literal"),
                        archive_sha256: skill.archive_sha256,
                    })
                    .collect()
            })
    }

    fn runtime_skills(
        &self,
        material: &[ResolvedAgentSkill],
    ) -> Result<Vec<AgentSkill>, AgentSkillResolutionError> {
        let locators = self
            .locators
            .lock()
            .unwrap()
            .pop_front()
            .expect("scripted runtime locators");
        Ok(material
            .iter()
            .zip(locators)
            .map(|(skill, source_url)| AgentSkill {
                id: skill.id.as_str().to_owned(),
                name: skill.name.clone(),
                version: Some(skill.version.clone()),
                archive_sha256: skill.archive_sha256.clone(),
                source_url,
            })
            .collect())
    }
}

#[derive(Default)]
struct ConnectionLossProbe {
    seen: Mutex<Vec<LiveAgentAttachmentIdentity>>,
}

#[async_trait::async_trait]
impl LiveAgentConnectionLossHandler for ConnectionLossProbe {
    async fn connection_lost(&self, attachment: LiveAgentAttachmentIdentity) {
        self.seen.lock().unwrap().push(attachment);
    }
}

struct NoopRecorder;

#[async_trait::async_trait]
impl layer2_core::sandbox::AgentUpdateRecorder for NoopRecorder {
    async fn record_update(
        &self,
        _id: &AgentId,
        _runtime_generation: u64,
        _assembly: &mut layer2_core::sandbox::AgentMessageAssembly,
        _update: &ConversationUpdate,
        _appended_at: String,
    ) -> Result<
        layer2_core::sandbox::AgentUpdateOutcome,
        layer2_core::sandbox::AgentConversationError,
    > {
        Ok(layer2_core::sandbox::AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        })
    }
}

fn channels() -> (
    ConversationInputSender,
    mpsc::Receiver<ConversationUpdate>,
    mpsc::Sender<ConversationUpdate>,
) {
    let input = ConversationInputSender::spawn(4, |_| async { Ok(()) });
    let (updates, receiver) = mpsc::channel(4);
    (input, receiver, updates)
}

mod cleanup_cases;
mod connection_recovery_cases;
mod first_message_cases;
mod fixture_models;
mod registry_cases;
mod skill_resolution_cases;
mod startup_cases;
use fixture_models::{agent_profile, sandbox, sandbox_spec, workspace, DEPLOYMENT_ID};
